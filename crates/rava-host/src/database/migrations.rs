//! Migrations: a plan's steps applied in order, each with its journal row in one transaction,
//! under SQLite's immediate lock so concurrent clients are serialized and an uncertain commit is
//! resolved by the next client that reads the journal under the same lock.
use super::sqlite::{HISTORY_TABLE, Migrator, VERSION_TABLE};
use super::types::*;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Migration {
    pub id: String,
    pub statements: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationPlan {
    pub namespace: String,
    pub steps: Vec<Migration>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationRecord {
    pub id: String,
    pub checksum: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationStatus {
    pub applied: Vec<MigrationRecord>,
    pub pending: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationReport {
    pub applied_now: Vec<MigrationRecord>,
    pub already_applied: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MigrationIssue {
    InvalidPlan,
    HistoryMismatch,
    JournalInvalid,
    Database(Box<DatabaseFailure>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationFailure {
    pub issue: MigrationIssue,
    pub completed: Vec<MigrationRecord>,
    pub uncertain: Option<MigrationRecord>,
}

impl MigrationFailure {
    pub fn of(issue: MigrationIssue) -> Self {
        Self {
            issue,
            completed: Vec::new(),
            uncertain: None,
        }
    }
}

const MAXIMUM_STEPS: usize = 1024;
const MAXIMUM_STATEMENTS: usize = 256;
const MAXIMUM_PLAN_BYTES: usize = 8 * 1024 * 1024;

/// `[A-Za-z][A-Za-z0-9_]{0,63}`
fn identifier(text: &str) -> bool {
    let bytes = text.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && bytes[0].is_ascii_alphabetic()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

/// Every check a plan needs before any lease or journal SQL.
pub(crate) fn validate(plan: &MigrationPlan) -> Result<(), MigrationFailure> {
    let invalid = || Err(MigrationFailure::of(MigrationIssue::InvalidPlan));
    if !identifier(&plan.namespace) || plan.steps.len() > MAXIMUM_STEPS {
        return invalid();
    }
    let mut total = 0usize;
    let mut seen = std::collections::BTreeSet::new();
    for step in &plan.steps {
        if !identifier(&step.id) || !seen.insert(step.id.as_str()) {
            return invalid();
        }
        if step.statements.is_empty() || step.statements.len() > MAXIMUM_STATEMENTS {
            return invalid();
        }
        for statement in &step.statements {
            if statement.trim().is_empty()
                || statement.len() > MAXIMUM_SQL_BYTES
                || statement.contains('\0')
                || masks_drift(statement)
            {
                return invalid();
            }
            total = total.saturating_add(statement.len());
        }
    }
    if total > MAXIMUM_PLAN_BYTES {
        return invalid();
    }
    Ok(())
}

/// Whether a migration statement uses `IF EXISTS`, `IF NOT EXISTS` or `CASCADE`, which can
/// hide schema drift. Words inside string literals, quoted names and comments do not count.
fn masks_drift(sql: &str) -> bool {
    let mut words = Vec::new();
    let mut chars = sql.chars().peekable();
    let mut word = String::new();
    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' | '`' | '[' => {
                let close = if c == '[' { ']' } else { c };
                for inner in chars.by_ref() {
                    if inner == close {
                        break;
                    }
                }
            }
            '-' if chars.peek() == Some(&'-') => {
                for inner in chars.by_ref() {
                    if inner == '\n' {
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut previous = ' ';
                for inner in chars.by_ref() {
                    if previous == '*' && inner == '/' {
                        break;
                    }
                    previous = inner;
                }
            }
            c if c.is_ascii_alphanumeric() || c == '_' => {
                word.push(c.to_ascii_uppercase());
                continue;
            }
            _ => {}
        }
        if !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words.iter().any(|word| word == "CASCADE")
        || words
            .windows(2)
            .any(|pair| pair[0] == "IF" && (pair[1] == "EXISTS" || pair[1] == "NOT"))
}

/// The step's checksum: SHA-256 over `RAVA-MIGRATION`, NUL, byte 1, then the namespace, the id
/// and the statements, each a big-endian u32 length and its UTF-8, the statements preceded by
/// their count.
pub fn checksum(namespace: &str, step: &Migration) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"RAVA-MIGRATION\0\x01");
    for text in [namespace, step.id.as_str()] {
        hash.update((text.len() as u32).to_be_bytes());
        hash.update(text.as_bytes());
    }
    hash.update((step.statements.len() as u32).to_be_bytes());
    for statement in &step.statements {
        hash.update((statement.len() as u32).to_be_bytes());
        hash.update(statement.as_bytes());
    }
    hash.finalize().into()
}

const HISTORY_SQL: &str = "CREATE TABLE __rava_migration_history (namespace TEXT NOT NULL CHECK (length(namespace) BETWEEN 1 AND 64), ordinal INTEGER NOT NULL CHECK (ordinal BETWEEN 1 AND 1024), id TEXT NOT NULL CHECK (length(id) BETWEEN 1 AND 64), checksum BLOB NOT NULL CHECK (length(checksum) = 32), PRIMARY KEY (namespace, ordinal), UNIQUE (namespace, id)) STRICT";
const VERSION_SQL: &str = "CREATE TABLE __rava_migration_version (singleton INTEGER NOT NULL PRIMARY KEY CHECK (singleton = 1), version INTEGER NOT NULL CHECK (version = 1)) STRICT";

fn database(failure: DatabaseFailure) -> MigrationFailure {
    MigrationFailure::of(MigrationIssue::Database(Box::new(failure)))
}

/// Inside an immediate transaction: create the journal when both tables are absent, check it
/// otherwise, and return the namespace's history checked against the plan's prefix.
fn journal(
    migrator: &Migrator<'_>,
    plan: &MigrationPlan,
) -> Result<Vec<MigrationRecord>, MigrationFailure> {
    let invalid = || MigrationFailure::of(MigrationIssue::JournalInvalid);
    let history = migrator.table_sql(HISTORY_TABLE).map_err(database)?;
    let version = migrator.table_sql(VERSION_TABLE).map_err(database)?;
    match (history, version) {
        (None, None) => {
            migrator.host(HISTORY_SQL).map_err(database)?;
            migrator.host(VERSION_SQL).map_err(database)?;
            migrator
                .host(&format!(
                    "INSERT INTO {VERSION_TABLE} (singleton, version) VALUES (1, 1)"
                ))
                .map_err(database)?;
        }
        (Some(history), Some(version)) if history == HISTORY_SQL && version == VERSION_SQL => {
            // Only the indexes backing the keys may sit on the journal, and the version table
            // holds its one row.
            let attached = migrator
                .count(&format!(
                    "SELECT count(*) FROM sqlite_schema WHERE lower(tbl_name) IN ('{HISTORY_TABLE}', '{VERSION_TABLE}') AND type <> 'table' AND sql IS NOT NULL"
                ))
                .map_err(database)?;
            let versions = migrator
                .count(&format!("SELECT count(*) FROM {VERSION_TABLE}"))
                .map_err(database)?;
            if attached != 0 || versions != 1 {
                return Err(invalid());
            }
        }
        _ => return Err(invalid()),
    }
    let rows = migrator.history(&plan.namespace).map_err(database)?;
    if rows.len() > MAXIMUM_STEPS {
        return Err(invalid());
    }
    let mut records = Vec::with_capacity(rows.len());
    for (index, (ordinal, id, checksum)) in rows.into_iter().enumerate() {
        if ordinal != index as i64 + 1 || !identifier(&id) || checksum.len() != 32 {
            return Err(invalid());
        }
        let checksum: [u8; 32] = checksum.try_into().map_err(|_| invalid())?;
        records.push(MigrationRecord { id, checksum });
    }
    if records.len() > plan.steps.len() {
        return Err(MigrationFailure::of(MigrationIssue::HistoryMismatch));
    }
    for (record, step) in records.iter().zip(&plan.steps) {
        if record.id != step.id || record.checksum != checksum(&plan.namespace, step) {
            return Err(MigrationFailure::of(MigrationIssue::HistoryMismatch));
        }
    }
    if plan.steps.is_empty() && !records.is_empty() {
        return Err(MigrationFailure::of(MigrationIssue::InvalidPlan));
    }
    Ok(records)
}

/// `migration status`, on the session thread.
pub(crate) fn status(
    migrator: &Migrator<'_>,
    plan: &MigrationPlan,
) -> Result<MigrationStatus, MigrationFailure> {
    migrator.host("BEGIN IMMEDIATE").map_err(database)?;
    match journal(migrator, plan) {
        Ok(applied) => {
            migrator.host("COMMIT").map_err(database)?;
            let pending = plan.steps[applied.len()..]
                .iter()
                .map(|step| step.id.clone())
                .collect();
            Ok(MigrationStatus { applied, pending })
        }
        Err(failure) => {
            let _ = migrator.host("ROLLBACK");
            Err(failure)
        }
    }
}

/// `apply migrations`, on the session thread: each pending step in its own immediate
/// transaction, rechecking the journal first, so a step a peer applied meanwhile is counted
/// and not run again.
pub(crate) fn apply(
    migrator: &Migrator<'_>,
    plan: &MigrationPlan,
) -> Result<MigrationReport, MigrationFailure> {
    let mut report = MigrationReport {
        applied_now: Vec::new(),
        already_applied: 0,
    };
    let fail = |report: &MigrationReport, mut failure: MigrationFailure| {
        failure.completed = report.applied_now.clone();
        failure
    };
    // The bootstrap and the first check have their own transaction, as status does.
    let mut applied = status(migrator, plan)
        .map_err(|failure| fail(&report, failure))?
        .applied
        .len();
    report.already_applied = applied as u64;
    while applied < plan.steps.len() {
        migrator
            .host("BEGIN IMMEDIATE")
            .map_err(|failure| fail(&report, database(failure)))?;
        let history = match journal(migrator, plan) {
            Ok(history) => history,
            Err(failure) => {
                let _ = migrator.host("ROLLBACK");
                return Err(fail(&report, failure));
            }
        };
        if history.len() > applied {
            // A peer applied it meanwhile; its checksum was checked with the history.
            let _ = migrator.host("ROLLBACK");
            report.already_applied += (history.len() - applied) as u64;
            applied = history.len();
            continue;
        }
        let step = &plan.steps[applied];
        let record = MigrationRecord {
            id: step.id.clone(),
            checksum: checksum(&plan.namespace, step),
        };
        let ran = step
            .statements
            .iter()
            .try_for_each(|statement| migrator.step(statement))
            .and_then(|()| {
                migrator.record(
                    &plan.namespace,
                    applied as i64 + 1,
                    &record.id,
                    &record.checksum,
                )
            });
        if let Err(failure) = ran {
            let _ = migrator.host("ROLLBACK");
            return Err(fail(&report, database(failure)));
        }
        let committed = migrator.host("COMMIT");
        #[cfg(test)]
        let committed = committed.and_then(|()| {
            if migrator.lost_commit() {
                Err(DatabaseFailure::new(
                    DatabaseOperation::Migrate,
                    DatabaseIssue::Storage,
                ))
            } else {
                Ok(())
            }
        });
        if let Err(failure) = committed {
            let mut failure = fail(&report, database(failure));
            failure.uncertain = Some(record);
            return Err(failure);
        }
        report.applied_now.push(record);
        applied += 1;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_are_checked_before_any_work() {
        let step = |id: &str, sql: &str| Migration {
            id: id.into(),
            statements: vec![sql.into()],
        };
        let plan = |steps| MigrationPlan {
            namespace: "app".into(),
            steps,
        };
        assert!(
            validate(&plan(vec![step(
                "create_items",
                "CREATE TABLE items (id INTEGER PRIMARY KEY)"
            )]))
            .is_ok()
        );
        for bad in [
            plan(vec![step("1st", "CREATE TABLE a (x)")]),
            plan(vec![
                step("a", "CREATE TABLE a (x)"),
                step("a", "CREATE TABLE b (x)"),
            ]),
            plan(vec![step("a", "CREATE TABLE IF NOT EXISTS a (x)")]),
            plan(vec![step("a", "DROP TABLE IF EXISTS a")]),
            plan(vec![step("a", "   ")]),
            MigrationPlan {
                namespace: "".into(),
                steps: vec![],
            },
        ] {
            assert!(validate(&bad).is_err(), "{bad:?}");
        }
        assert!(
            validate(&plan(vec![step(
                "a",
                "CREATE TABLE a (note TEXT DEFAULT 'if exists')"
            )]))
            .is_ok()
        );
    }

    #[test]
    fn the_checksum_frames_every_part() {
        let step = Migration {
            id: "a".into(),
            statements: vec!["CREATE TABLE a (x)".into()],
        };
        let mut moved = step.clone();
        moved.statements = vec!["CREATE TABLE a (x) ".into()];
        assert_ne!(checksum("app", &step), checksum("app", &moved));
        assert_ne!(checksum("app", &step), checksum("ap", &step));
        assert_eq!(checksum("app", &step), checksum("app", &step.clone()));
    }
}
