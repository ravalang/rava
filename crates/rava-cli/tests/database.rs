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
