//! `Rava.Database` with SQLite on both engines: a migration, a parameterized insert, a query
//! read through a cursor, cells read by kind, and refusals by the grant's rights.
#![cfg(unix)]
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

const PROGRAM: &str = "domain Shop
import Rava.Database as Database
import Rava.IO as IO
import Rava.String as Strings

def plan() ret Database.MigrationPlan =
  return Database.MigrationPlan { namespace: \"shop\", steps: [Database.Migration { id: \"create_items\", statements: [\"CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL, price INTEGER NOT NULL)\"] }] }

def describe(row of Database.Row) ret String =
  let name be when call Database.column value(at: call index(value: 0), in: row)
    is perfect with cell then
      yield when call Database.column string(from: cell)
        is perfect with text then
          yield text
        is imperfect with _ then
          yield \"?\"
    is imperfect with _ then
      yield \"?\"
  let price be when call Database.column value(at: call index(value: 1), in: row)
    is perfect with cell then
      yield when call Database.column integer(from: cell)
        is perfect with number then
          yield call Strings.render integer(value: number, base: Strings.NumberBase.Decimal)
        is imperfect with _ then
          yield \"?\"
    is imperfect with _ then
      yield \"?\"
  return call concatenate(left: name, right: call concatenate(left: \" \", right: price))

def main(store of Database.DatabaseGrant) ret Outcome of String because Database.DatabaseFailure requires [FileRead, FileWrite, Network, State] =
  let selected be (call Database.select database(named: \"shop.db\", create: true, from: store))?
  let migrated be when call Database.apply migrations(in: call plan(), using: selected, wait: IO.Wait.Unbounded)
    is perfect with report then
      yield true
    is imperfect with _ then
      yield false
  let lease be (call Database.lease database(using: selected, wait: IO.Wait.Unbounded))?
  let insert be Database.Statement { sql: \"INSERT INTO items (name, price) VALUES (?1, ?2)\", parameters: [Database.Parameter.Characters with \"tea\", Database.Parameter.Integer with 250] }
  let executed be (call Database.execute statement(value: insert, in: lease, wait: IO.Wait.Unbounded))?
  let query be Database.Statement { sql: \"SELECT name, price FROM items\", parameters: [] }
  let cursor be (call Database.query rows(for: query, in: executed.lease, wait: IO.Wait.Unbounded))?
  let step be (call Database.next row(in: cursor, wait: IO.Wait.Unbounded))?
  let finished be (call Database.finish rows(in: step.cursor, wait: IO.Wait.Unbounded))?
  let released be (call Database.release database(in: finished.lease, wait: IO.Wait.Unbounded))?
  let suffix be when migrated
    is true then
      yield \" migrated\"
    is false then
      yield \" not migrated\"
  return when step.row
    is present with row then
      yield perfect with call concatenate(left: call describe(row: row), right: suffix)
    is absent then
      yield perfect with \"no row\"
";

/// A read-only grant may read, but its insert is refused by the authorizer.
const READ_ONLY: &str = "domain Reader
import Rava.Database as Database
import Rava.IO as IO

def main(store of Database.DatabaseGrant) ret String requires [FileRead, FileWrite, Network, State] =
  let reading be when call Database.restrict database(actions: [Database.DatabaseAction.Read], from: store)
    is perfect with grant then
      yield grant
    is imperfect with _ then
      return \"not narrowed\"
  let selected be when call Database.select database(named: \"shop.db\", create: false, from: reading)
    is perfect with grant then
      yield grant
    is imperfect with _ then
      return \"not selected\"
  return when call Database.lease database(using: selected, wait: IO.Wait.Unbounded)
    is perfect with lease then
      yield when call Database.execute statement(value: Database.Statement { sql: \"DELETE FROM items\", parameters: [] }, in: lease, wait: IO.Wait.Unbounded)
        is perfect with executed then
          let closed be when call Database.close database(in: executed.lease)
            is anything then
              yield ()
          yield \"deleted\"
        is imperfect with failure then
          yield when failure.reason
            is Database.DatabaseIssue.Denied then
              yield \"denied\"
            is anything then
              yield \"other\"
    is imperfect with _ then
      yield \"no lease\"
";

/// Row helpers: NULL against a missing column against an empty rowset, empty text, duplicate
/// names, a typed codec error and its zero-origin context, a malformed row, and a cursor that
/// goes on after a codec failure.
const ROWS: &str = "domain Rows
import Rava.Database as Database
import Rava.IO as IO

def issue(failure of Database.RowFailure) ret String =
  return when failure.reason
    is Database.RowIssue.MalformedRow then
      yield \"malformed\"
    is Database.RowIssue.MissingColumn then
      yield \"missing\"
    is Database.RowIssue.AmbiguousColumn then
      yield \"ambiguous\"
    is Database.RowIssue.NullDisallowed then
      yield \"null\"
    is Database.RowIssue.WrongKind with _ then
      yield when failure.context.at
        is present with place then
          yield when place.value == 0
            is true then
              yield \"kind@0\"
            is false then
              yield \"kind@other\"
        is absent then
          yield \"kind\"

def cell(at position of Nat, in row of Database.Row) ret Database.SqlValue =
  return when call Database.column value(at: call index(value: position), in: row)
    is perfect with value then
      yield value
    is imperfect with _ then
      yield Database.SqlValue.Null

def checks(row of Database.Row) ret String =
  let null be when call Database.column value(at: call index(value: 0), in: row)
    is perfect with Database.SqlValue.Null then
      yield \"null-cell\"
    is perfect with _ then
      yield \"other-cell\"
    is imperfect with failure then
      yield call issue(failure: failure)
  let refused be when call Database.column string(from: call cell(at: 0, in: row))
    is perfect with _ then
      yield \"text\"
    is imperfect with failure then
      yield call issue(failure: failure)
  let missing be when call Database.column value(at: call index(value: 4), in: row)
    is perfect with _ then
      yield \"found\"
    is imperfect with failure then
      yield call issue(failure: failure)
  let empty be when call Database.column string(from: call cell(at: 1, in: row))
    is perfect with \"\" then
      yield \"empty-text\"
    is perfect with _ then
      yield \"text\"
    is imperfect with failure then
      yield call issue(failure: failure)
  let blob be when call cell(at: 2, in: row)
    is Database.SqlValue.Binary with _ then
      yield \"blob\"
    is anything then
      yield \"not-blob\"
  let ambiguous be when call Database.named column(named: \"a\", in: row)
    is perfect with _ then
      yield \"one\"
    is imperfect with failure then
      yield call issue(failure: failure)
  let unnamed be when call Database.named column(named: \"zz\", in: row)
    is perfect with absent then
      yield \"absent\"
    is perfect with present with _ then
      yield \"present\"
    is imperfect with failure then
      yield call issue(failure: failure)
  let kind be when call Database.column integer(from: call cell(at: 3, in: row))
    is perfect with _ then
      yield \"number number\"
    is imperfect with failure then
      yield call concatenate(left: call issue(failure: failure), right: call concatenate(left: \" \", right: call issue(failure: call Database.at database column(at: call index(value: 0), failure: failure))))
  let malformed be when call Database.column value(at: call index(value: 0), in: Database.Row { columns: [Database.Column { name: \"x\", native_type: \"TEXT\" }], values: [] })
    is perfect with _ then
      yield \"well-formed\"
    is imperfect with failure then
      yield call issue(failure: failure)
  return call concatenate(left: null, right: call concatenate(left: \" \", right: call concatenate(left: refused, right: call concatenate(left: \" \", right: call concatenate(left: missing, right: call concatenate(left: \" \", right: call concatenate(left: empty, right: call concatenate(left: \" \", right: call concatenate(left: blob, right: call concatenate(left: \" \", right: call concatenate(left: ambiguous, right: call concatenate(left: \" \", right: call concatenate(left: unnamed, right: call concatenate(left: \" \", right: call concatenate(left: kind, right: call concatenate(left: \" \", right: malformed))))))))))))))))

def main(store of Database.DatabaseGrant) ret Outcome of String because Database.DatabaseFailure requires [FileRead, FileWrite, Network, State] =
  let selected be (call Database.select database(named: \"shop.db\", create: true, from: store))?
  let lease be (call Database.lease database(using: selected, wait: IO.Wait.Unbounded))?
  let shapes be Database.Statement { sql: \"SELECT NULL AS a, '' AS a, x'' AS b, 'word' AS c\", parameters: [] }
  let cursor be (call Database.query rows(for: shapes, in: lease, wait: IO.Wait.Unbounded))?
  let step be (call Database.next row(in: cursor, wait: IO.Wait.Unbounded))?
  let shaped be when step.row
    is present with row then
      yield call checks(row: row)
    is absent then
      yield \"no row\"
  let finished be (call Database.finish rows(in: step.cursor, wait: IO.Wait.Unbounded))?
  let words be Database.Statement { sql: \"SELECT 'word' UNION ALL SELECT 'more'\", parameters: [] }
  let reading be (call Database.query rows(for: words, in: finished.lease, wait: IO.Wait.Unbounded))?
  let first be (call Database.next row(in: reading, wait: IO.Wait.Unbounded))?
  let decoded be when first.row
    is present with row then
      yield when call Database.column integer(from: call cell(at: 0, in: row))
        is perfect with _ then
          yield \"decoded\"
        is imperfect with _ then
          yield \"refused\"
    is absent then
      yield \"no row\"
  let second be (call Database.next row(in: first.cursor, wait: IO.Wait.Unbounded))?
  let continued be when second.row
    is present with _ then
      yield \"continued\"
    is absent then
      yield \"stopped\"
  let done be (call Database.finish rows(in: second.cursor, wait: IO.Wait.Unbounded))?
  let nothing be Database.Statement { sql: \"SELECT 1 WHERE 0\", parameters: [] }
  let blank be (call Database.query rows(for: nothing, in: done.lease, wait: IO.Wait.Unbounded))?
  let ended be (call Database.next row(in: blank, wait: IO.Wait.Unbounded))?
  let empty be when ended.row
    is present with _ then
      yield \"rows\"
    is absent then
      yield \"empty\"
  let closed be (call Database.finish rows(in: ended.cursor, wait: IO.Wait.Unbounded))?
  let released be (call Database.release database(in: closed.lease, wait: IO.Wait.Unbounded))?
  return perfect with call concatenate(left: shaped, right: call concatenate(left: \" \", right: call concatenate(left: decoded, right: call concatenate(left: \" \", right: call concatenate(left: continued, right: call concatenate(left: \" \", right: empty))))))
";

struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-database-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("data")).unwrap();
        let root = root.canonicalize().unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        fs::write(root.join("shop.rava"), PROGRAM).unwrap();
        fs::write(root.join("reader.rava"), READ_ONLY).unwrap();
        fs::write(root.join("rows.rava"), ROWS).unwrap();
        fs::write(
            root.join("store.toml"),
            "schema = 2\nprofile = \"local-v1\"\n[bindings]\nstore = \"store\"\n[grants.store]\nkind = \"database\"\ndriver = \"sqlite-v1\"\nroot = \"data\"\ndatabases = [\"shop.db\"]\nactions = [\"read\", \"write\", \"create\", \"migrate\"]\n",
        )
        .unwrap();
        Self { root, bundle }
    }
    fn rava(&self, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rava"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") && key != "RAVA_RUNTIME_LIB" {
                command.env_remove(key);
            }
        }
        command
            .current_dir(&self.root)
            .env("RAVA_STANDARD_LIBRARY", &self.bundle)
            .args(args)
            .output()
            .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn run(fixture: &Fixture, action: &str, program: &str) -> String {
    let output = fixture.rava(&[action, program, "--grants", "store.toml"]);
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    assert!(
        output.status.success(),
        "{action}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    stdout
}

#[test]
fn a_program_migrates_writes_and_reads_a_database_on_both_engines() {
    for action in ["reference", "run"] {
        let fixture = Fixture::new();
        assert_eq!(
            run(&fixture, action, "shop.rava"),
            "perfect(\"tea 250 migrated\")",
            "{action}"
        );
        assert!(fixture.root.join("data/shop.db").is_file());
        assert_eq!(run(&fixture, action, "reader.rava"), "denied", "{action}");
    }
}

#[test]
fn row_helpers_tell_null_missing_and_empty_apart_and_a_codec_failure_keeps_the_cursor() {
    for action in ["reference", "run"] {
        let fixture = Fixture::new();
        assert_eq!(
            run(&fixture, action, "rows.rava"),
            "perfect(\"null-cell null missing empty-text blob ambiguous absent kind kind@0 malformed refused continued empty\")",
            "{action}"
        );
    }
}
