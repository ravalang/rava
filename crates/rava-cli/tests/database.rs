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

/// A unique name inserted twice: the failure says what happened and keeps the SQL and the
/// bound value out of what it shows.
const FAILING: &str = "domain Fail
import Rava.Database as Database
import Rava.IO as IO

def plan() ret Database.MigrationPlan =
  return Database.MigrationPlan { namespace: \"shop\", steps: [Database.Migration { id: \"create_items\", statements: [\"CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE)\"] }] }

def main(store of Database.DatabaseGrant) ret Outcome of String because Database.DatabaseFailure requires [FileRead, FileWrite, Network, State] =
  let selected be (call Database.select database(named: \"shop.db\", create: true, from: store))?
  let migrated be when call Database.apply migrations(in: call plan(), using: selected, wait: IO.Wait.Unbounded)
    is perfect with _ then
      yield true
    is imperfect with _ then
      yield false
  let lease be (call Database.lease database(using: selected, wait: IO.Wait.Unbounded))?
  let insert be Database.Statement { sql: \"INSERT INTO items (name) VALUES (?1)\", parameters: [Database.Parameter.Characters with \"secret-value\"] }
  let first be (call Database.execute statement(value: insert, in: lease, wait: IO.Wait.Unbounded))?
  let second be (call Database.execute statement(value: insert, in: first.lease, wait: IO.Wait.Unbounded))?
  let released be (call Database.release database(in: second.lease, wait: IO.Wait.Unbounded))?
  return perfect with \"inserted twice\"
";

/// A statement SQLite cannot read, made through a helper, and a constraint failure made
/// directly: each failure names the program's own line, and the first SQLite's byte.
const ORIGINS: &str = "domain Origins
import Rava.Database as Database
import Rava.IO as IO

def plan() ret Database.MigrationPlan =
  return Database.MigrationPlan { namespace: \"shop\", steps: [Database.Migration { id: \"create_items\", statements: [\"CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL)\"] }] }

def misspelt(in lease of Database.Lease) ret Outcome of Database.Executed because Database.DatabaseFailure requires [FileRead, FileWrite, Network, State] =
  return call Database.execute statement(value: Database.Statement { sql: \"SELECT name FRM items\", parameters: [] }, in: lease, wait: IO.Wait.Unbounded)

def place(of failure of Database.DatabaseFailure) ret List of Nat =
  let offset be when failure.context.sql_offset
    is present with byte then
      yield byte
    is absent then
      yield 0
  return [failure.context.origin.line, failure.context.origin.column, offset]

def main(store of Database.DatabaseGrant) ret Outcome of (List of (List of Nat)) because Database.DatabaseFailure requires [FileRead, FileWrite, Network, State] =
  let selected be (call Database.select database(named: \"shop.db\", create: true, from: store))?
  let migrated be when call Database.apply migrations(in: call plan(), using: selected, wait: IO.Wait.Unbounded)
    is perfect with _ then
      yield true
    is imperfect with _ then
      yield false
  let lease be (call Database.lease database(using: selected, wait: IO.Wait.Unbounded))?
  let first be when call misspelt(in: lease)
    is perfect with done then
      let released be (call Database.release database(in: done.lease, wait: IO.Wait.Unbounded))?
      yield []
    is imperfect with failure then
      yield call place(of: failure)
  let again be (call Database.lease database(using: selected, wait: IO.Wait.Unbounded))?
  let insert be Database.Statement { sql: \"INSERT INTO items (name) VALUES (NULL)\", parameters: [] }
  let second be when call Database.execute statement(value: insert, in: again, wait: IO.Wait.Unbounded)
    is perfect with done then
      let released be (call Database.release database(in: done.lease, wait: IO.Wait.Unbounded))?
      yield []
    is imperfect with failure then
      yield call place(of: failure)
  return perfect with [first, second]
";

/// A program that runs into a constraint, a missing table, a denied write, a row limit and a
/// transaction left open, and then still finds the one live lease its grant allows.
const FAULTS: &str = "domain Faults
import Rava.Database as Database
import Rava.IO as IO

def plan() ret Database.MigrationPlan =
  return Database.MigrationPlan { namespace: \"shop\", steps: [Database.Migration { id: \"create_items\", statements: [\"CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE)\"] }] }

def word(failure of Database.DatabaseFailure) ret String =
  return when failure.reason
    is Database.DatabaseIssue.Constraint then
      yield \"constraint\"
    is Database.DatabaseIssue.Denied then
      yield \"denied\"
    is Database.DatabaseIssue.InvalidState then
      yield \"state\"
    is Database.DatabaseIssue.InvalidStatement then
      yield \"invalid\"
    is Database.DatabaseIssue.LimitExceeded with Database.DatabaseLimit.Rows then
      yield \"rows\"
    is anything then
      yield \"other\"

def attempt(running sql of String, using grant of Database.DatabaseGrant) ret String requires [FileRead, FileWrite, Network, State] =
  return when call Database.lease database(using: grant, wait: IO.Wait.Unbounded)
    is perfect with lease then
      yield when call Database.execute statement(value: Database.Statement { sql: sql, parameters: [] }, in: lease, wait: IO.Wait.Unbounded)
        is perfect with executed then
          yield when call Database.release database(in: executed.lease, wait: IO.Wait.Unbounded)
            is perfect with _ then
              yield \"done\"
            is imperfect with failure then
              yield call word(failure: failure)
        is imperfect with failure then
          yield call word(failure: failure)
    is imperfect with failure then
      yield call word(failure: failure)

def overflow(using grant of Database.DatabaseGrant) ret String requires [FileRead, FileWrite, Network, State] =
  return when call Database.lease database(using: grant, wait: IO.Wait.Unbounded)
    is perfect with lease then
      yield when call Database.query rows(for: Database.Statement { sql: \"SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3\", parameters: [] }, in: lease, wait: IO.Wait.Unbounded)
        is perfect with cursor then
          yield when call Database.finish rows(in: cursor, wait: IO.Wait.Unbounded)
            is perfect with finished then
              yield when call Database.release database(in: finished.lease, wait: IO.Wait.Unbounded)
                is perfect with _ then
                  yield \"drained\"
                is imperfect with failure then
                  yield call word(failure: failure)
            is imperfect with failure then
              yield call word(failure: failure)
        is imperfect with failure then
          yield call word(failure: failure)
    is imperfect with failure then
      yield call word(failure: failure)

def abandoned(using grant of Database.DatabaseGrant) ret String requires [FileRead, FileWrite, Network, State] =
  return when call Database.lease database(using: grant, wait: IO.Wait.Unbounded)
    is perfect with lease then
      yield when call Database.begin transaction(in: lease, options: Database.TransactionOptions { isolation: Database.Isolation.Serializable, read_only: false }, wait: IO.Wait.Unbounded)
        is perfect with open then
          yield when call Database.execute statement(value: Database.Statement { sql: \"INSERT INTO items (name) VALUES ('coffee')\", parameters: [] }, in: open, wait: IO.Wait.Unbounded)
            is perfect with executed then
              yield when call Database.release database(in: executed.lease, wait: IO.Wait.Unbounded)
                is perfect with _ then
                  yield \"released\"
                is imperfect with failure then
                  yield call word(failure: failure)
            is imperfect with failure then
              yield call word(failure: failure)
        is imperfect with failure then
          yield call word(failure: failure)
    is imperfect with failure then
      yield call word(failure: failure)

def main(store of Database.DatabaseGrant) ret Outcome of String because Database.DatabaseFailure requires [FileRead, FileWrite, Network, State] =
  let selected be (call Database.select database(named: \"shop.db\", create: true, from: store))?
  let migrated be when call Database.apply migrations(in: call plan(), using: selected, wait: IO.Wait.Unbounded)
    is perfect with _ then
      yield true
    is imperfect with _ then
      yield false
  let first be call attempt(running: \"INSERT INTO items (name) VALUES ('tea')\", using: selected)
  let again be call attempt(running: \"INSERT INTO items (name) VALUES ('tea')\", using: selected)
  let missing be call attempt(running: \"INSERT INTO missing VALUES (1)\", using: selected)
  let reading be (call Database.restrict database(actions: [Database.DatabaseAction.Read], from: selected))?
  let denied be call attempt(running: \"DELETE FROM items\", using: reading)
  let overflowed be call overflow(using: selected)
  let open be call abandoned(using: selected)
  # With one live lease allowed, a session any failure left behind would hold this off.
  let lease be (call Database.lease database(using: selected, wait: IO.Wait.For with call duration(nanoseconds: 5000000000)))?
  let cursor be (call Database.query rows(for: Database.Statement { sql: \"SELECT count(*) FROM items\", parameters: [] }, in: lease, wait: IO.Wait.Unbounded))?
  let step be (call Database.next row(in: cursor, wait: IO.Wait.Unbounded))?
  let finished be (call Database.finish rows(in: step.cursor, wait: IO.Wait.Unbounded))?
  let released be (call Database.release database(in: finished.lease, wait: IO.Wait.Unbounded))?
  let left be when step.row
    is present with row then
      yield when call Database.column value(at: call index(value: 0), in: row)
        is perfect with Database.SqlValue.Integer with 1 then
          yield \"one row\"
        is anything then
          yield \"rows changed\"
    is absent then
      yield \"no count\"
  return perfect with call concatenate(left: first, right: call concatenate(left: \" \", right: call concatenate(left: again, right: call concatenate(left: \" \", right: call concatenate(left: missing, right: call concatenate(left: \" \", right: call concatenate(left: denied, right: call concatenate(left: \" \", right: call concatenate(left: overflowed, right: call concatenate(left: \" \", right: call concatenate(left: open, right: call concatenate(left: \" \", right: left))))))))))))
";

/// Scenario D: a router selects one tenant database per request and narrows it to reading for
/// the tenant's code, and a thousand tenants share the parent's eight leases.
const TENANTS: &str = "domain Tenants
import Rava.Database as Database
import Rava.IO as IO
import Rava.String as Strings

def plan() ret Database.MigrationPlan =
  return Database.MigrationPlan { namespace: \"shop\", steps: [Database.Migration { id: \"create_items\", statements: [\"CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL)\"] }] }

def tenant(number of Int) ret String =
  return call concatenate(left: \"tenant-\", right: call concatenate(left: call Strings.render integer(value: number, base: Strings.NumberBase.Decimal), right: \".db\"))

# The tenant's own code holds a read-only grant for its database and nothing else.
def tenant code(number of Int, grant of Database.DatabaseGrant) ret Outcome of Int because Database.DatabaseFailure requires [FileRead, FileWrite, Network, State] =
  let escaped be when call Database.select database(named: call tenant(number: number + 1), create: false, from: grant)
    is perfect with _ then
      yield 1
    is imperfect with _ then
      yield 0
  let lease be (call Database.lease database(using: grant, wait: IO.Wait.For with call duration(nanoseconds: 5000000000)))?
  let cursor be (call Database.query rows(for: Database.Statement { sql: \"SELECT count(*) FROM items\", parameters: [] }, in: lease, wait: IO.Wait.Unbounded))?
  let step be (call Database.next row(in: cursor, wait: IO.Wait.Unbounded))?
  let finished be (call Database.finish rows(in: step.cursor, wait: IO.Wait.Unbounded))?
  let released be (call Database.release database(in: finished.lease, wait: IO.Wait.Unbounded))?
  return perfect with escaped

# The router selects the tenant's database for each request and narrows it to reading.
def serve(number of Int, from store of Database.DatabaseGrant) ret Outcome of Int because Database.DatabaseFailure requires [FileRead, FileWrite, Network, State] =
  let selected be (call Database.select database(named: call tenant(number: number), create: true, from: store))?
  let migrated be when call Database.apply migrations(in: call plan(), using: selected, wait: IO.Wait.Unbounded)
    is perfect with _ then
      yield true
    is imperfect with _ then
      yield false
  let reading be (call Database.restrict database(actions: [Database.DatabaseAction.Read], from: selected))?
  return call tenant code(number: number, grant: reading)

def main(store of Database.DatabaseGrant) ret Outcome of String because Database.DatabaseFailure requires [FileRead, FileWrite, Network, State] =
  let escapes be repeat with state be (0, 0)
    when state.left == 1000
      is true then
        finish with state.right
      is false then
        let escaped be call serve(number: state.left, from: store)?
        next with (state.left + 1, state.right + escaped)
  return perfect with call concatenate(left: \"1000 tenants, escapes: \", right: call Strings.render integer(value: escapes, base: Strings.NumberBase.Decimal))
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
        fs::write(root.join("failing.rava"), FAILING).unwrap();
        fs::write(root.join("origins.rava"), ORIGINS).unwrap();
        fs::write(root.join("faults.rava"), FAULTS).unwrap();
        fs::write(root.join("tenants.rava"), TENANTS).unwrap();
        let grant = "schema = 2\nprofile = \"local-v1\"\n[bindings]\nstore = \"store\"\n[grants.store]\nkind = \"database\"\ndriver = \"sqlite-v1\"\nroot = \"data\"\n";
        fs::write(
            root.join("faults.toml"),
            format!("{grant}databases = [\"shop.db\"]\nactions = [\"read\", \"write\", \"create\", \"migrate\"]\n[grants.store.limits]\nmaximum_live_leases = 1\nmaximum_rows = 2\n"),
        )
        .unwrap();
        fs::write(
            root.join("tenants.toml"),
            format!("{grant}databases = \"any\"\nactions = [\"read\", \"write\", \"create\", \"migrate\"]\n"),
        )
        .unwrap();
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
    run_with(fixture, action, program, "store.toml")
}

fn run_with(fixture: &Fixture, action: &str, program: &str, grants: &str) -> String {
    let output = fixture.rava(&[action, program, "--grants", grants]);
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

#[test]
fn a_failure_shows_what_happened_and_keeps_sql_and_values_out() {
    for action in ["reference", "run"] {
        let fixture = Fixture::new();
        let shown = run(&fixture, action, "failing.rava");
        for part in [
            "reason: Rava.Database.DatabaseIssue.Constraint",
            "operation: Rava.Database.DatabaseOperation.Execute",
            "commitment: Rava.Database.Commitment.RolledBack",
            "code: present(\"SQLITE_CONSTRAINT_UNIQUE\")",
            "cleanup: []",
            "sql_offset: absent",
            "origin: Rava.Failure.Origin { source: \"failing.rava\", line: 18, column: 17 }",
        ] {
            assert!(shown.contains(part), "{action}: {part} in {shown}");
        }
        for protected in ["secret-value", "INSERT", "items"] {
            assert!(
                !shown.contains(protected),
                "{action}: {protected} in {shown}"
            );
        }
    }
}

#[test]
fn a_failure_names_the_program_line_of_its_call_and_where_sqlite_stopped() {
    for action in ["reference", "run"] {
        let fixture = Fixture::new();
        assert_eq!(
            run(&fixture, action, "origins.rava"),
            "perfect([[9, 10, 16], [35, 22, 0]])",
            "{action}"
        );
    }
}

#[test]
fn a_program_that_runs_into_failures_leaves_no_session_behind() {
    for action in ["reference", "run"] {
        let fixture = Fixture::new();
        assert_eq!(
            run_with(&fixture, action, "faults.rava", "faults.toml"),
            "perfect(\"done constraint invalid denied rows state one row\")",
            "{action}"
        );
    }
}

#[test]
fn a_router_serves_a_thousand_tenants_from_one_pool() {
    for action in ["reference", "run"] {
        let fixture = Fixture::new();
        assert_eq!(
            run_with(&fixture, action, "tenants.rava", "tenants.toml"),
            "perfect(\"1000 tenants, escapes: 0\")",
            "{action}"
        );
        assert_eq!(
            fs::read_dir(fixture.root.join("data")).unwrap().count(),
            1000
        );
    }
}
