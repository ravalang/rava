//! The SQLite driver. Each session runs on its own host thread, which owns the connection and
//! any statement a cursor keeps open, so a cursor needs no self-referential storage and a
//! deadline or cancellation can interrupt a running step from the caller's thread. The
//! authorizer checks every statement's rights by what it does.
use super::sqlite_memory::{self, NativeBudget};
use super::sqlite_vfs::{self, Context, Root, StorageTotal};
use super::types::*;
use crate::database_policy::DatabaseActions;
use rusqlite::{
    Connection, OpenFlags,
    hooks::{AuthAction, AuthContext, Authorization},
    limits::Limit,
    types::ValueRef,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

/// Faults the host's tests inject into the sessions of one database name.
#[cfg(test)]
pub(crate) mod faults {
    use std::sync::Mutex;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Fault {
        /// ROLLBACK fails as an I/O error would make it fail.
        Rollback,
        /// The session cannot be reset for its pool.
        Reset,
        /// Closing never finishes.
        Close,
        /// A migration step commits, and its acknowledgement is lost.
        LostCommit,
    }

    static FAULTS: Mutex<Vec<(String, Fault)>> = Mutex::new(Vec::new());

    pub(crate) fn inject(database: &str, fault: Fault) {
        FAULTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((database.to_owned(), fault));
    }

    pub(crate) fn active(database: &str, fault: Fault) -> bool {
        FAULTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|(name, held)| name == database && *held == fault)
    }
}

/// Which statements the authorizer admits.
const ORDINARY: u8 = 0;
const HOST: u8 = 1;
const MIGRATION: u8 = 2;

/// SQLite functions application SQL may not call: clock and randomness, which need their own
/// grants, and connection history, which could cross pool users.
const REFUSED_FUNCTIONS: [&str; 15] = [
    "random",
    "randomblob",
    "current_date",
    "current_time",
    "current_timestamp",
    "date",
    "time",
    "datetime",
    "julianday",
    "unixepoch",
    "strftime",
    "timediff",
    "changes",
    "total_changes",
    "last_insert_rowid",
];

/// The tables the migration journal uses; ordinary SQL may not touch them.
pub(crate) const HISTORY_TABLE: &str = "__rava_migration_history";
pub(crate) const VERSION_TABLE: &str = "__rava_migration_version";

/// Whether a column default reaches clock, randomness or connection history: one of its
/// identifiers, outside string and blob literals and comments, is a refused function or a
/// `CURRENT_*` keyword. SQLite codes a default into each insert without asking the authorizer, so
/// such a table is refused where it is made and where a session first meets it. SQLite keeps a
/// default's comments in the schema, and text this scanner cannot close (a literal, quoted name
/// or block comment without its end) is refused rather than read past.
pub(crate) fn forbidden_default(expression: &str) -> bool {
    let refused = |name: &str| {
        REFUSED_FUNCTIONS
            .iter()
            .any(|refused| refused.eq_ignore_ascii_case(name))
    };
    let mut characters = expression.chars().peekable();
    while let Some(character) = characters.next() {
        let closing = match character {
            '\'' => {
                let mut closed = false;
                while let Some(next) = characters.next() {
                    if next == '\'' && characters.next_if_eq(&'\'').is_none() {
                        closed = true;
                        break;
                    }
                }
                if !closed {
                    return true;
                }
                continue;
            }
            '-' if characters.next_if_eq(&'-').is_some() => {
                for next in characters.by_ref() {
                    if next == '\n' {
                        break;
                    }
                }
                continue;
            }
            '/' if characters.next_if_eq(&'*').is_some() => {
                let mut previous = ' ';
                let mut closed = false;
                for next in characters.by_ref() {
                    if previous == '*' && next == '/' {
                        closed = true;
                        break;
                    }
                    previous = next;
                }
                if !closed {
                    return true;
                }
                continue;
            }
            '"' => Some('"'),
            '`' => Some('`'),
            '[' => Some(']'),
            _ => None,
        };
        let mut name = String::new();
        if let Some(closing) = closing {
            let mut closed = false;
            while let Some(next) = characters.next() {
                if next == closing && (closing == ']' || characters.next_if_eq(&closing).is_none())
                {
                    closed = true;
                    break;
                }
                name.push(next);
            }
            if !closed {
                return true;
            }
        } else if character.is_ascii_alphabetic() || character == '_' {
            name.push(character);
            while let Some(next) = characters
                .next_if(|next| next.is_ascii_alphanumeric() || *next == '_' || *next == '$')
            {
                name.push(next);
            }
        } else {
            continue;
        }
        if refused(&name) {
            return true;
        }
    }
    false
}

/// Whether any table of the database has a forbidden column default. Run with host rights.
fn refused_default(connection: &Connection) -> rusqlite::Result<bool> {
    let mut defaults = connection.prepare(
        "SELECT c.dflt_value FROM sqlite_schema AS s, pragma_table_xinfo(s.name) AS c \
         WHERE s.type = 'table' AND c.dflt_value IS NOT NULL",
    )?;
    let mut rows = defaults.query([])?;
    while let Some(row) = rows.next()? {
        if forbidden_default(&row.get::<_, String>(0)?) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn journal_table(table: &str) -> bool {
    table.eq_ignore_ascii_case(HISTORY_TABLE) || table.eq_ignore_ascii_case(VERSION_TABLE)
}

/// The authorizer's decision for one action. `created` is the index the statement being
/// prepared creates, whose reindex is part of creating it.
fn authorize(
    context: AuthContext<'_>,
    mode: u8,
    rights: DatabaseActions,
    created: &mut Option<String>,
) -> Authorization {
    use AuthAction::*;
    if mode == HOST {
        return Authorization::Allow;
    }
    let allow = |held: bool| {
        if held {
            Authorization::Allow
        } else {
            Authorization::Deny
        }
    };
    let migration = mode == MIGRATION;
    match context.action {
        Select | Recursive => Authorization::Allow,
        // A migration runs under the migrate right: it may read and change data and the schema
        // table its changes maintain, but never the journal itself.
        Read { table_name, .. } => allow(!journal_table(table_name) && (migration || rights.read)),
        Insert { table_name } | Delete { table_name } | Update { table_name, .. } => {
            allow(!journal_table(table_name) && (migration || rights.write))
        }
        Function { function_name } => allow(
            !REFUSED_FUNCTIONS
                .iter()
                .any(|refused| refused.eq_ignore_ascii_case(function_name)),
        ),
        CreateTable { table_name } | DropTable { table_name } | AlterTable { table_name, .. } => {
            allow(migration && !journal_table(table_name))
        }
        CreateIndex {
            index_name,
            table_name,
        } => {
            *created = Some(index_name.to_owned());
            allow(migration && !journal_table(table_name))
        }
        DropIndex { table_name, .. } => allow(migration && !journal_table(table_name)),
        Reindex { index_name } => allow(migration && created.as_deref() == Some(index_name)),
        CreateView { .. } | DropView { .. } => allow(migration),
        // Pragmas, attachment, transactions, temporary objects, triggers, virtual tables and
        // maintenance commands are refused in application and migration SQL alike.
        _ => Authorization::Deny,
    }
}

/// A session's stop requests and the work it may still do, shared with its progress handler.
/// The work total is the launch grant's, shared by every session of its pool; the rest
/// belongs to this session.
#[derive(Debug, Default)]
pub(crate) struct Meter {
    /// Work units left; `u64::MAX` when the grant sets no total.
    pub work: Arc<AtomicU64>,
    /// Set by the caller to stop a running step: cancellation or an expired deadline.
    pub stop: AtomicBool,
    /// Why the caller stopped it: `STOP_CANCELLED` or `STOP_DEADLINE`.
    pub reason: AtomicU8,
    /// Set by the progress handler when the work total ran out.
    pub exhausted: AtomicBool,
    /// Set by the authorizer when it refuses an action of the statement being prepared. SQLite
    /// reports a refused function as a plain error and a refused read as an authorization
    /// error; both are `Denied`.
    pub refused: AtomicBool,
    /// The deadline of the running command, which the busy handler waits within.
    pub deadline: std::sync::Mutex<Option<Instant>>,
}

impl Meter {
    pub(crate) fn charge(&self, units: u64) -> bool {
        self.work
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                left.checked_sub(units)
            })
            .is_ok()
    }
}

const STOP_CANCELLED: u8 = 1;
const STOP_DEADLINE: u8 = 2;

/// How a session is opened.
#[derive(Clone, Debug)]
pub(crate) struct Opening {
    pub root: Arc<Root>,
    pub database: String,
    pub rights: DatabaseActions,
    pub create: bool,
    pub totals: Vec<StorageTotal>,
    /// The launch grant's work total.
    pub work: Arc<AtomicU64>,
    /// The session's native byte bound.
    pub native_bytes: u64,
}

/// Per-statement bounds of a query.
#[derive(Clone, Copy, Debug)]
pub(crate) struct QueryLimits {
    pub rows: Option<u64>,
    pub result_bytes: Option<u64>,
}

enum Command {
    Execute(
        Statement,
        mpsc::SyncSender<Result<CommandReceipt, DatabaseFailure>>,
    ),
    Query(
        Statement,
        QueryLimits,
        mpsc::SyncSender<Result<(), DatabaseFailure>>,
    ),
    Next(mpsc::SyncSender<Result<Option<Row>, DatabaseFailure>>),
    Finish(mpsc::SyncSender<Result<CommandReceipt, DatabaseFailure>>),
    /// Close the connection; the thread then ends.
    Close(mpsc::SyncSender<Result<(), DatabaseIssue>>),
    /// Begin a transaction: deferred when the first flag is set; the second makes a writing
    /// session read-only until the transaction ends.
    Begin(bool, bool, mpsc::SyncSender<Result<(), DatabaseFailure>>),
    Commit(mpsc::SyncSender<Result<CommandReceipt, DatabaseFailure>>),
    Rollback(mpsc::SyncSender<Result<CommandReceipt, DatabaseFailure>>),
    /// Verify the baseline state for reuse: no transaction, every statement finalized.
    Reset(mpsc::SyncSender<bool>),
    /// Statements run in migration mode, then the journal work in host mode.
    Migrate(Box<dyn FnOnce(&mut Migrator<'_>) + Send>),
}

/// A session's connection as a migration sees it: SQL in migration mode or host mode.
pub(crate) struct Migrator<'a> {
    connection: &'a Connection,
    mode: &'a AtomicU8,
    meter: &'a Meter,
    #[cfg(test)]
    database: &'a str,
}

impl Migrator<'_> {
    /// Whether a test loses the acknowledgement of this session's step commits.
    #[cfg(test)]
    pub(crate) fn lost_commit(&self) -> bool {
        faults::active(self.database, faults::Fault::LostCommit)
    }

    /// Run `sql` with the host's own rights: journal and transaction statements.
    pub(crate) fn host(&self, sql: &str) -> Result<(), DatabaseFailure> {
        self.mode.store(HOST, Ordering::Release);
        let result = self
            .connection
            .execute_batch(sql)
            .map_err(|error| failure(DatabaseOperation::Migrate, &error, self.meter));
        self.mode.store(ORDINARY, Ordering::Release);
        result
    }
    /// Run one rowless migration statement under the migration subset.
    pub(crate) fn step(&self, sql: &str) -> Result<(), DatabaseFailure> {
        self.mode.store(MIGRATION, Ordering::Release);
        self.meter.refused.store(false, Ordering::Release);
        let result = (|| {
            let mut statement = self
                .connection
                .prepare(sql)
                .map_err(|error| failure(DatabaseOperation::Migrate, &error, self.meter))?;
            if statement.column_count() > 0 || statement.parameter_count() > 0 {
                return Err(DatabaseFailure::new(
                    DatabaseOperation::Migrate,
                    DatabaseIssue::UnsupportedStatement,
                ));
            }
            statement
                .raw_execute()
                .map_err(|error| failure(DatabaseOperation::Migrate, &error, self.meter))?;
            drop(statement);
            self.mode.store(HOST, Ordering::Release);
            if refused_default(self.connection)
                .map_err(|error| failure(DatabaseOperation::Migrate, &error, self.meter))?
            {
                return Err(DatabaseFailure::new(
                    DatabaseOperation::Migrate,
                    DatabaseIssue::Denied,
                ));
            }
            Ok(())
        })();
        self.mode.store(ORDINARY, Ordering::Release);
        result
    }
    /// Read the journal's rows for `namespace` with host rights.
    pub(crate) fn history(
        &self,
        namespace: &str,
    ) -> Result<Vec<(i64, String, Vec<u8>)>, DatabaseFailure> {
        self.mode.store(HOST, Ordering::Release);
        let result = (|| {
            let mut statement = self
                .connection
                .prepare(&format!(
                    "SELECT ordinal, id, checksum FROM {HISTORY_TABLE} WHERE namespace = ?1 ORDER BY ordinal LIMIT 1025"
                ))
                .map_err(|error| failure(DatabaseOperation::Migrate, &error, self.meter))?;
            let rows = statement
                .query_map([namespace], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .map_err(|error| failure(DatabaseOperation::Migrate, &error, self.meter))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|error| failure(DatabaseOperation::Migrate, &error, self.meter))
        })();
        self.mode.store(ORDINARY, Ordering::Release);
        result
    }
    /// A count the host reads with its own rights.
    pub(crate) fn count(&self, sql: &str) -> Result<i64, DatabaseFailure> {
        self.mode.store(HOST, Ordering::Release);
        let result = self
            .connection
            .query_row(sql, [], |row| row.get::<_, i64>(0))
            .map_err(|error| failure(DatabaseOperation::Migrate, &error, self.meter));
        self.mode.store(ORDINARY, Ordering::Release);
        result
    }
    /// Whether a table exists, and its SQL, read with host rights.
    pub(crate) fn table_sql(&self, table: &str) -> Result<Option<String>, DatabaseFailure> {
        self.mode.store(HOST, Ordering::Release);
        let result = self
            .connection
            .query_row(
                "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = ?1",
                [table],
                |row| row.get::<_, String>(0),
            )
            .map(Some)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                error => Err(failure(DatabaseOperation::Migrate, &error, self.meter)),
            });
        self.mode.store(ORDINARY, Ordering::Release);
        result
    }
    /// Insert one journal row with host rights.
    pub(crate) fn record(
        &self,
        namespace: &str,
        ordinal: i64,
        id: &str,
        checksum: &[u8],
    ) -> Result<(), DatabaseFailure> {
        self.mode.store(HOST, Ordering::Release);
        let result = self
            .connection
            .execute(
                &format!("INSERT INTO {HISTORY_TABLE} (namespace, ordinal, id, checksum) VALUES (?1, ?2, ?3, ?4)"),
                rusqlite::params![namespace, ordinal, id, checksum],
            )
            .map(|_| ())
            .map_err(|error| failure(DatabaseOperation::Migrate, &error, self.meter));
        self.mode.store(ORDINARY, Ordering::Release);
        result
    }
}

/// A session: a SQLite connection on its own thread.
pub(crate) struct Session {
    commands: mpsc::Sender<Command>,
    interrupt: rusqlite::InterruptHandle,
    meter: Arc<Meter>,
    context: Arc<Context>,
    native: Arc<NativeBudget>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub database: String,
    pub write: bool,
    /// The last transaction observation, kept across operations.
    pub transaction: Commitment,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("database", &self.database)
            .field("write", &self.write)
            .finish_non_exhaustive()
    }
}

thread_local! {
    /// The meter of the session this thread runs, for the busy handler.
    static METER: std::cell::RefCell<Option<Arc<Meter>>> = const { std::cell::RefCell::new(None) };
}

/// Wait for a lock until the command's deadline or a stop, a little at a time.
fn busy(_attempts: i32) -> bool {
    let waiting = METER.with(|meter| {
        meter.borrow().as_ref().is_some_and(|meter| {
            !meter.stop.load(Ordering::Acquire)
                && meter
                    .deadline
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_none_or(|at| Instant::now() < at)
        })
    });
    if waiting {
        std::thread::sleep(Duration::from_millis(2));
    }
    waiting
}

/// A safe symbolic name for an extended result code: its own name when it has one here,
/// otherwise its primary code's name.
fn code_name(code: i32) -> String {
    use rusqlite::ffi;
    let extended = match code {
        ffi::SQLITE_BUSY_RECOVERY => Some("SQLITE_BUSY_RECOVERY"),
        ffi::SQLITE_BUSY_SNAPSHOT => Some("SQLITE_BUSY_SNAPSHOT"),
        ffi::SQLITE_BUSY_TIMEOUT => Some("SQLITE_BUSY_TIMEOUT"),
        ffi::SQLITE_LOCKED_SHAREDCACHE => Some("SQLITE_LOCKED_SHAREDCACHE"),
        ffi::SQLITE_READONLY_RECOVERY => Some("SQLITE_READONLY_RECOVERY"),
        ffi::SQLITE_READONLY_CANTLOCK => Some("SQLITE_READONLY_CANTLOCK"),
        ffi::SQLITE_READONLY_ROLLBACK => Some("SQLITE_READONLY_ROLLBACK"),
        ffi::SQLITE_READONLY_DBMOVED => Some("SQLITE_READONLY_DBMOVED"),
        ffi::SQLITE_READONLY_CANTINIT => Some("SQLITE_READONLY_CANTINIT"),
        ffi::SQLITE_READONLY_DIRECTORY => Some("SQLITE_READONLY_DIRECTORY"),
        ffi::SQLITE_CANTOPEN_ISDIR => Some("SQLITE_CANTOPEN_ISDIR"),
        ffi::SQLITE_CANTOPEN_FULLPATH => Some("SQLITE_CANTOPEN_FULLPATH"),
        ffi::SQLITE_CANTOPEN_SYMLINK => Some("SQLITE_CANTOPEN_SYMLINK"),
        ffi::SQLITE_CORRUPT_INDEX => Some("SQLITE_CORRUPT_INDEX"),
        ffi::SQLITE_ABORT_ROLLBACK => Some("SQLITE_ABORT_ROLLBACK"),
        ffi::SQLITE_CONSTRAINT_CHECK => Some("SQLITE_CONSTRAINT_CHECK"),
        ffi::SQLITE_CONSTRAINT_FOREIGNKEY => Some("SQLITE_CONSTRAINT_FOREIGNKEY"),
        ffi::SQLITE_CONSTRAINT_NOTNULL => Some("SQLITE_CONSTRAINT_NOTNULL"),
        ffi::SQLITE_CONSTRAINT_PRIMARYKEY => Some("SQLITE_CONSTRAINT_PRIMARYKEY"),
        ffi::SQLITE_CONSTRAINT_TRIGGER => Some("SQLITE_CONSTRAINT_TRIGGER"),
        ffi::SQLITE_CONSTRAINT_UNIQUE => Some("SQLITE_CONSTRAINT_UNIQUE"),
        ffi::SQLITE_CONSTRAINT_ROWID => Some("SQLITE_CONSTRAINT_ROWID"),
        ffi::SQLITE_CONSTRAINT_DATATYPE => Some("SQLITE_CONSTRAINT_DATATYPE"),
        _ => None,
    };
    let primary = match code & 0xff {
        ffi::SQLITE_ERROR => "SQLITE_ERROR",
        ffi::SQLITE_INTERNAL => "SQLITE_INTERNAL",
        ffi::SQLITE_PERM => "SQLITE_PERM",
        ffi::SQLITE_ABORT => "SQLITE_ABORT",
        ffi::SQLITE_BUSY => "SQLITE_BUSY",
        ffi::SQLITE_LOCKED => "SQLITE_LOCKED",
        ffi::SQLITE_NOMEM => "SQLITE_NOMEM",
        ffi::SQLITE_READONLY => "SQLITE_READONLY",
        ffi::SQLITE_INTERRUPT => "SQLITE_INTERRUPT",
        ffi::SQLITE_IOERR => "SQLITE_IOERR",
        ffi::SQLITE_CORRUPT => "SQLITE_CORRUPT",
        ffi::SQLITE_NOTFOUND => "SQLITE_NOTFOUND",
        ffi::SQLITE_FULL => "SQLITE_FULL",
        ffi::SQLITE_CANTOPEN => "SQLITE_CANTOPEN",
        ffi::SQLITE_PROTOCOL => "SQLITE_PROTOCOL",
        ffi::SQLITE_SCHEMA => "SQLITE_SCHEMA",
        ffi::SQLITE_TOOBIG => "SQLITE_TOOBIG",
        ffi::SQLITE_CONSTRAINT => "SQLITE_CONSTRAINT",
        ffi::SQLITE_MISMATCH => "SQLITE_MISMATCH",
        ffi::SQLITE_MISUSE => "SQLITE_MISUSE",
        ffi::SQLITE_NOLFS => "SQLITE_NOLFS",
        ffi::SQLITE_AUTH => "SQLITE_AUTH",
        ffi::SQLITE_RANGE => "SQLITE_RANGE",
        ffi::SQLITE_NOTADB => "SQLITE_NOTADB",
        _ => return format!("SQLITE_UNKNOWN_{code}"),
    };
    extended.unwrap_or(primary).to_owned()
}

/// The contract's mapping of a SQLite failure to an issue.
fn failure(
    operation: DatabaseOperation,
    error: &rusqlite::Error,
    meter: &Meter,
) -> DatabaseFailure {
    use rusqlite::ffi;
    let (issue, code) = match error {
        rusqlite::Error::SqliteFailure(failure, _)
        | rusqlite::Error::SqlInputError { error: failure, .. } => {
            let extended = failure.extended_code;
            let refused = meter.refused.swap(false, Ordering::AcqRel);
            let issue = match extended & 0xff {
                ffi::SQLITE_ERROR if refused => DatabaseIssue::Denied,
                ffi::SQLITE_BUSY if extended == ffi::SQLITE_BUSY_SNAPSHOT => {
                    DatabaseIssue::Conflict
                }
                ffi::SQLITE_BUSY | ffi::SQLITE_LOCKED => DatabaseIssue::Busy,
                ffi::SQLITE_CONSTRAINT => DatabaseIssue::Constraint,
                // A read-only root whose hot journal needs rolling back cannot recover it.
                ffi::SQLITE_READONLY
                    if matches!(
                        extended,
                        ffi::SQLITE_READONLY_ROLLBACK | ffi::SQLITE_READONLY_RECOVERY
                    ) =>
                {
                    DatabaseIssue::Storage
                }
                ffi::SQLITE_AUTH | ffi::SQLITE_PERM | ffi::SQLITE_READONLY => DatabaseIssue::Denied,
                ffi::SQLITE_CANTOPEN => DatabaseIssue::Unavailable,
                ffi::SQLITE_IOERR | ffi::SQLITE_CORRUPT | ffi::SQLITE_NOTADB => {
                    DatabaseIssue::Storage
                }
                ffi::SQLITE_FULL => DatabaseIssue::Storage,
                ffi::SQLITE_INTERRUPT if meter.exhausted.load(Ordering::Acquire) => {
                    DatabaseIssue::LimitExceeded(DatabaseLimit::Work)
                }
                ffi::SQLITE_INTERRUPT => match meter.reason.load(Ordering::Acquire) {
                    STOP_CANCELLED => DatabaseIssue::Cancelled,
                    STOP_DEADLINE => DatabaseIssue::DeadlineExceeded,
                    _ => DatabaseIssue::Unavailable,
                },
                ffi::SQLITE_RANGE => DatabaseIssue::ParameterCount,
                ffi::SQLITE_ERROR => DatabaseIssue::InvalidStatement,
                ffi::SQLITE_TOOBIG => DatabaseIssue::LimitExceeded(DatabaseLimit::ValueBytes),
                ffi::SQLITE_NOMEM => DatabaseIssue::LimitExceeded(DatabaseLimit::NativeBytes),
                _ => DatabaseIssue::Unavailable,
            };
            (issue, Some(code_name(extended)))
        }
        rusqlite::Error::MultipleStatement => (DatabaseIssue::InvalidStatement, None),
        rusqlite::Error::NulError(_) => (DatabaseIssue::InvalidStatement, None),
        rusqlite::Error::Utf8Error(index, _) => (DatabaseIssue::InvalidEncoding(*index), None),
        _ => (DatabaseIssue::Unavailable, None),
    };
    let sql_offset = match error {
        rusqlite::Error::SqlInputError { offset, .. } => u64::try_from(*offset).ok(),
        _ => None,
    };
    DatabaseFailure {
        code,
        sql_offset,
        ..DatabaseFailure::new(operation, issue)
    }
}

/// Check a statement's text and parameters before any native work.
/// Whether SQL holds nothing but spaces and comments.
fn only_comments(sql: &str) -> bool {
    let mut rest = sql.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix("--") {
            rest = after
                .split_once('\n')
                .map_or("", |(_, tail)| tail)
                .trim_start();
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after
                .split_once("*/")
                .map_or("", |(_, tail)| tail)
                .trim_start();
        } else {
            return rest.is_empty();
        }
    }
}

fn admit(statement: &Statement, operation: DatabaseOperation) -> Result<(), DatabaseFailure> {
    let refuse = |issue| Err(DatabaseFailure::new(operation, issue));
    if statement.sql.len() > MAXIMUM_SQL_BYTES {
        return refuse(DatabaseIssue::LimitExceeded(DatabaseLimit::SqlBytes));
    }
    if statement.sql.contains('\0') || only_comments(&statement.sql) {
        return refuse(DatabaseIssue::InvalidStatement);
    }
    if statement.parameters.len() > MAXIMUM_PARAMETERS {
        return refuse(DatabaseIssue::LimitExceeded(DatabaseLimit::Parameters));
    }
    for (index, parameter) in statement.parameters.iter().enumerate() {
        match parameter {
            Parameter::Boolean(_) | Parameter::Decimal(_) => {
                return refuse(DatabaseIssue::UnsupportedType(index));
            }
            Parameter::Null(SqlType::Boolean | SqlType::Decimal) => {
                return refuse(DatabaseIssue::UnsupportedType(index));
            }
            Parameter::Approximate(value) if !value.is_finite() => {
                return refuse(DatabaseIssue::OutOfRange(index));
            }
            Parameter::Characters(text) if text.len() > MAXIMUM_CELL_BYTES => {
                return refuse(DatabaseIssue::LimitExceeded(DatabaseLimit::ValueBytes));
            }
            Parameter::Binary(bytes) if bytes.len() > MAXIMUM_CELL_BYTES => {
                return refuse(DatabaseIssue::LimitExceeded(DatabaseLimit::ValueBytes));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Prepare one statement whose placeholders are exactly `?1` to `?n`, and bind them.
fn prepare<'c>(
    connection: &'c Connection,
    statement: &Statement,
    operation: DatabaseOperation,
    meter: &Meter,
) -> Result<rusqlite::Statement<'c>, DatabaseFailure> {
    if !meter.charge(statement.sql.len() as u64) {
        return Err(DatabaseFailure::new(
            operation,
            DatabaseIssue::LimitExceeded(DatabaseLimit::Work),
        ));
    }
    meter.refused.store(false, Ordering::Release);
    let mut prepared = connection
        .prepare(&statement.sql)
        .map_err(|error| failure(operation, &error, meter))?;
    let count = prepared.parameter_count();
    let dense = (1..=count)
        .all(|index| prepared.parameter_name(index) == Some(format!("?{index}").as_str()));
    if !dense || count != statement.parameters.len() {
        return Err(DatabaseFailure::new(
            operation,
            DatabaseIssue::ParameterCount,
        ));
    }
    for (index, parameter) in statement.parameters.iter().enumerate() {
        let position = index + 1;
        let bound = match parameter {
            Parameter::Null(_) => prepared.raw_bind_parameter(position, rusqlite::types::Null),
            Parameter::Integer(value) => prepared.raw_bind_parameter(position, value),
            Parameter::Approximate(value) => prepared.raw_bind_parameter(position, value),
            Parameter::Characters(text) => prepared.raw_bind_parameter(position, text),
            Parameter::Binary(bytes) => prepared.raw_bind_parameter(position, bytes),
            Parameter::Boolean(_) | Parameter::Decimal(_) => {
                return Err(DatabaseFailure::new(
                    operation,
                    DatabaseIssue::UnsupportedType(index),
                ));
            }
        };
        bound.map_err(|error| failure(operation, &error, meter))?;
        let payload = match parameter {
            Parameter::Characters(text) => text.len(),
            Parameter::Binary(bytes) => bytes.len(),
            _ => 8,
        };
        if !meter.charge(payload as u64) {
            return Err(DatabaseFailure::new(
                operation,
                DatabaseIssue::LimitExceeded(DatabaseLimit::Work),
            ));
        }
    }
    Ok(prepared)
}

/// One row as the contract's values, within the cell and row bounds.
fn row(statement: &rusqlite::Row<'_>, columns: &[Column]) -> Result<(Row, usize), DatabaseFailure> {
    let next = DatabaseOperation::Next;
    let mut values = Vec::with_capacity(columns.len());
    let mut columns_out = Vec::with_capacity(columns.len());
    let mut bytes = 0usize;
    for (index, column) in columns.iter().enumerate() {
        let value = statement
            .get_ref(index)
            .map_err(|_| DatabaseFailure::new(next, DatabaseIssue::Unavailable))?;
        let (value, native, size) = match value {
            ValueRef::Null => (SqlValue::Null, "NULL", 0),
            ValueRef::Integer(value) => (SqlValue::Integer(value), "INTEGER", 8),
            ValueRef::Real(value) if value.is_finite() => (SqlValue::Approximate(value), "REAL", 8),
            ValueRef::Real(_) => {
                return Err(DatabaseFailure::new(next, DatabaseIssue::OutOfRange(index)));
            }
            ValueRef::Text(text) => {
                if text.len() > MAXIMUM_CELL_BYTES {
                    return Err(DatabaseFailure::new(
                        next,
                        DatabaseIssue::LimitExceeded(DatabaseLimit::ValueBytes),
                    ));
                }
                let text = std::str::from_utf8(text).map_err(|_| {
                    DatabaseFailure::new(next, DatabaseIssue::InvalidEncoding(index))
                })?;
                (SqlValue::Characters(text.to_owned()), "TEXT", text.len())
            }
            ValueRef::Blob(blob) => {
                if blob.len() > MAXIMUM_CELL_BYTES {
                    return Err(DatabaseFailure::new(
                        next,
                        DatabaseIssue::LimitExceeded(DatabaseLimit::ValueBytes),
                    ));
                }
                (SqlValue::Binary(blob.to_vec()), "BLOB", blob.len())
            }
        };
        bytes = bytes.saturating_add(size + column.name.len() + native.len());
        if bytes > MAXIMUM_ROW_BYTES {
            return Err(DatabaseFailure::new(
                next,
                DatabaseIssue::LimitExceeded(DatabaseLimit::RowBytes),
            ));
        }
        values.push(value);
        columns_out.push(Column {
            name: column.name.clone(),
            native_type: native.to_owned(),
        });
    }
    Ok((
        Row {
            columns: columns_out,
            values,
        },
        bytes,
    ))
}

impl Session {
    /// Open a session on its own thread. Nothing runs before the pragmas and the authorizer
    /// are installed.
    pub(crate) fn open(opening: Opening, deadline: Instant) -> Result<Self, DatabaseFailure> {
        let acquire = DatabaseOperation::Acquire;
        sqlite_memory::install()
            .map_err(|_| DatabaseFailure::new(acquire, DatabaseIssue::Unavailable))?;
        sqlite_vfs::register()
            .map_err(|_| DatabaseFailure::new(acquire, DatabaseIssue::Unavailable))?;
        if !sqlite_vfs::recorded_engine() {
            return Err(DatabaseFailure::new(acquire, DatabaseIssue::Unavailable));
        }
        let write = opening.rights.write || opening.rights.migrate;
        let context = Context::new(opening.root.clone(), !write, opening.totals.clone());
        let filename = context.filename(&opening.database);
        let (commands, receiver) = mpsc::channel::<Command>();
        let (ready, opened) = mpsc::sync_channel(1);
        let meter = Arc::new(Meter {
            work: opening.work.clone(),
            ..Meter::default()
        });
        let session_meter = meter.clone();
        let native = NativeBudget::new(opening.native_bytes);
        let owned = native.clone();
        let rights = opening.rights;
        let create = opening.create && write;
        let database = opening.database.clone();
        let thread = std::thread::Builder::new()
            .name("rava-sqlite".into())
            .spawn(move || {
                METER.with(|slot| *slot.borrow_mut() = Some(meter.clone()));
                sqlite_memory::own(owned);
                let mut flags = OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_EXRESCODE;
                flags |= if write {
                    OpenFlags::SQLITE_OPEN_READ_WRITE
                } else {
                    OpenFlags::SQLITE_OPEN_READ_ONLY
                };
                if create {
                    flags |= OpenFlags::SQLITE_OPEN_CREATE;
                }
                let mode = Arc::new(AtomicU8::new(HOST));
                let opened_connection = (|| -> Result<Connection, DatabaseFailure> {
                    let connection =
                        Connection::open_with_flags_and_vfs(&filename, flags, sqlite_vfs::VFS_NAME)
                            .map_err(|error| failure(acquire, &error, &meter))?;
                    connection
                        .execute_batch(&format!(
                            "PRAGMA journal_mode = DELETE; PRAGMA synchronous = EXTRA; \
                             PRAGMA fullfsync = ON; PRAGMA locking_mode = NORMAL; PRAGMA foreign_keys = ON; \
                             PRAGMA trusted_schema = OFF; PRAGMA temp_store = MEMORY; \
                             PRAGMA mmap_size = 0; PRAGMA query_only = {};",
                            if write { "OFF" } else { "ON" }
                        ))
                        .map_err(|error| failure(acquire, &error, &meter))?;
                    connection
                        .set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
                        .map_err(|error| failure(acquire, &error, &meter))?;
                    for (limit, value) in [
                        (Limit::SQLITE_LIMIT_SQL_LENGTH, MAXIMUM_SQL_BYTES as i32),
                        (
                            Limit::SQLITE_LIMIT_VARIABLE_NUMBER,
                            MAXIMUM_PARAMETERS as i32,
                        ),
                        (Limit::SQLITE_LIMIT_LENGTH, MAXIMUM_CELL_BYTES as i32),
                        (Limit::SQLITE_LIMIT_ATTACHED, 0),
                    ] {
                        connection
                            .set_limit(limit, value)
                            .map_err(|error| failure(acquire, &error, &meter))?;
                    }
                    connection
                        .busy_handler(Some(busy))
                        .map_err(|error| failure(acquire, &error, &meter))?;
                    let progress = meter.clone();
                    connection
                        .progress_handler(
                            1024,
                            Some(move || {
                                if progress.stop.load(Ordering::Acquire) {
                                    return true;
                                }
                                if !progress.charge(1024) {
                                    progress.exhausted.store(true, Ordering::Release);
                                    return true;
                                }
                                false
                            }),
                        )
                        .map_err(|error| failure(acquire, &error, &meter))?;
                    let decided = mode.clone();
                    let refusals = meter.clone();
                    let mut created = None;
                    connection
                        .authorizer(Some(move |context: AuthContext<'_>| {
                            let decision = authorize(
                                context,
                                decided.load(Ordering::Acquire),
                                rights,
                                &mut created,
                            );
                            if matches!(decision, Authorization::Deny) {
                                refusals.refused.store(true, Ordering::Release);
                            }
                            decision
                        }))
                        .map_err(|error| failure(acquire, &error, &meter))?;
                    if refused_default(&connection)
                        .map_err(|error| failure(acquire, &error, &meter))?
                    {
                        return Err(DatabaseFailure::new(acquire, DatabaseIssue::Denied));
                    }
                    mode.store(ORDINARY, Ordering::Release);
                    Ok(connection)
                })();
                let connection = match opened_connection {
                    Ok(connection) => {
                        let _ = ready.send(Ok(connection.get_interrupt_handle()));
                        connection
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                serve(connection, receiver, mode, meter, database);
            })
            .map_err(|_| DatabaseFailure::new(acquire, DatabaseIssue::Unavailable))?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        let interrupt = match opened.recv_timeout(remaining) {
            Ok(Ok(interrupt)) => interrupt,
            Ok(Err(mut error)) => {
                if context.take_full() {
                    error.issue = DatabaseIssue::LimitExceeded(DatabaseLimit::Storage);
                }
                if error.issue == DatabaseIssue::LimitExceeded(DatabaseLimit::NativeBytes)
                    && !native.take_refused()
                {
                    error.issue = DatabaseIssue::Unavailable;
                }
                let _ = thread.join();
                return Err(error);
            }
            Err(_) => {
                return Err(DatabaseFailure::new(
                    acquire,
                    DatabaseIssue::DeadlineExceeded,
                ));
            }
        };
        Ok(Self {
            commands,
            interrupt,
            meter: session_meter,
            context,
            native,
            thread: Some(thread),
            database: opening.database,
            write,
            transaction: Commitment::NotSubmitted,
        })
    }

    /// Send a command and wait for its reply within `deadline`, interrupting the running step
    /// when the deadline passes or `cancelled` is set.
    fn call<T>(
        &self,
        make: impl FnOnce(mpsc::SyncSender<T>) -> Command,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<T, DatabaseIssue> {
        let (reply, answer) = mpsc::sync_channel(1);
        self.meter.stop.store(false, Ordering::Release);
        self.meter.reason.store(0, Ordering::Release);
        self.meter.exhausted.store(false, Ordering::Release);
        *self
            .meter
            .deadline
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(deadline);
        self.commands
            .send(make(reply))
            .map_err(|_| DatabaseIssue::Unavailable)?;
        let mut stopped = None;
        loop {
            match answer.recv_timeout(Duration::from_millis(20)) {
                // A reply that raced a stop still wins: it is what the engine observed.
                Ok(value) => return Ok(value),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(stopped.unwrap_or(DatabaseIssue::Unavailable));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if stopped.is_none() {
                        let reason = if cancelled() {
                            Some(DatabaseIssue::Cancelled)
                        } else if Instant::now() >= deadline {
                            Some(DatabaseIssue::DeadlineExceeded)
                        } else {
                            None
                        };
                        if let Some(reason) = reason {
                            self.meter.reason.store(
                                if reason == DatabaseIssue::Cancelled {
                                    STOP_CANCELLED
                                } else {
                                    STOP_DEADLINE
                                },
                                Ordering::Release,
                            );
                            self.meter.stop.store(true, Ordering::Release);
                            self.interrupt.interrupt();
                            stopped = Some(reason);
                        }
                    }
                }
            }
        }
    }

    fn deliver<T>(
        &mut self,
        operation: DatabaseOperation,
        result: Result<Result<T, DatabaseFailure>, DatabaseIssue>,
    ) -> Result<T, DatabaseFailure> {
        match result {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(mut failure)) => {
                if failure.issue == DatabaseIssue::Storage && self.context.take_full() {
                    failure.issue = DatabaseIssue::LimitExceeded(DatabaseLimit::Storage);
                }
                // The engine's out-of-memory error is this request's limit only when this
                // session's bound refused an allocation.
                if failure.issue == DatabaseIssue::LimitExceeded(DatabaseLimit::NativeBytes)
                    && !self.native.take_refused()
                {
                    failure.issue = DatabaseIssue::Unavailable;
                }
                Err(failure)
            }
            Err(issue) => Err(DatabaseFailure {
                commitment: Commitment::Unknown,
                ..DatabaseFailure::new(operation, issue)
            }),
        }
    }

    pub(crate) fn execute(
        &mut self,
        statement: Statement,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<CommandReceipt, DatabaseFailure> {
        admit(&statement, DatabaseOperation::Execute)?;
        let result = self.call(
            |reply| Command::Execute(statement, reply),
            deadline,
            cancelled,
        );
        let result = self.deliver(DatabaseOperation::Execute, result);
        if let Ok(receipt) = &result {
            self.transaction = receipt.commitment;
        }
        result
    }

    pub(crate) fn query(
        &mut self,
        statement: Statement,
        limits: QueryLimits,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), DatabaseFailure> {
        admit(&statement, DatabaseOperation::Query)?;
        let result = self.call(
            |reply| Command::Query(statement, limits, reply),
            deadline,
            cancelled,
        );
        self.deliver(DatabaseOperation::Query, result)
    }

    pub(crate) fn next(
        &mut self,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Row>, DatabaseFailure> {
        let result = self.call(Command::Next, deadline, cancelled);
        self.deliver(DatabaseOperation::Next, result)
    }

    pub(crate) fn finish(
        &mut self,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<CommandReceipt, DatabaseFailure> {
        let result = self.call(Command::Finish, deadline, cancelled);
        let result = self.deliver(DatabaseOperation::Finish, result);
        if let Ok(receipt) = &result {
            self.transaction = receipt.commitment;
        }
        result
    }

    pub(crate) fn begin(
        &mut self,
        read_only: bool,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), DatabaseFailure> {
        let result = self.call(
            |reply| Command::Begin(read_only || !self.write, read_only && self.write, reply),
            deadline,
            cancelled,
        );
        let result = self.deliver(DatabaseOperation::Begin, result);
        if result.is_ok() {
            self.transaction = Commitment::InTransaction;
        }
        result
    }

    pub(crate) fn commit(
        &mut self,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<CommandReceipt, DatabaseFailure> {
        let result = self.call(Command::Commit, deadline, cancelled);
        let result = self.deliver(DatabaseOperation::Commit, result);
        self.transaction = match &result {
            Ok(receipt) => receipt.commitment,
            Err(failure) => failure.commitment,
        };
        result
    }

    pub(crate) fn rollback(
        &mut self,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<CommandReceipt, DatabaseFailure> {
        let result = self.call(Command::Rollback, deadline, cancelled);
        let result = self.deliver(DatabaseOperation::Rollback, result);
        self.transaction = match &result {
            Ok(receipt) => receipt.commitment,
            Err(failure) => failure.commitment,
        };
        result
    }

    /// Whether the session is in its baseline state and may return to its pool.
    pub(crate) fn reset(&mut self) -> bool {
        let (reply, answer) = mpsc::sync_channel(1);
        self.commands.send(Command::Reset(reply)).is_ok() && answer.recv().unwrap_or(false)
    }

    /// Run a migration's work on the session thread.
    /// The invocation's one deadline bounds busy waits on the journal lock, and the deadline,
    /// cancellation and revocation stop a running step as they do for any statement.
    pub(crate) fn migrate<T: Send + 'static>(
        &mut self,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
        work: impl FnOnce(&mut Migrator<'_>) -> T + Send + 'static,
    ) -> Result<T, DatabaseFailure> {
        self.call(
            |reply| {
                Command::Migrate(Box::new(move |migrator| {
                    let _ = reply.send(work(migrator));
                }))
            },
            deadline,
            cancelled,
        )
        .map_err(|issue| DatabaseFailure::new(DatabaseOperation::Migrate, issue))
    }
}

impl Session {
    /// Settle and discard the session: stop a running step, roll back an open transaction,
    /// close the connection and end its thread, all within the cleanup grace, under a process
    /// guard ticket. Returns what is known of the transaction and each cleanup failure.
    pub(crate) fn discard(
        mut self,
        guard: Option<(crate::process_guard::ProcessGuard, Duration)>,
    ) -> (Commitment, Vec<CleanupFailure>) {
        let grace = guard
            .as_ref()
            .map_or(Duration::from_secs(2), |(_, grace)| *grace);
        let ticket = guard.and_then(|(guard, grace)| guard.reserve(grace).ok());
        if let Some(ticket) = &ticket {
            // The cleanup interval starts now.
            ticket.cancel();
        }
        self.meter.stop.store(true, Ordering::Release);
        self.interrupt.interrupt();
        let mut cleanup = Vec::new();
        let mut commitment = self.transaction;
        if self.transaction == Commitment::InTransaction {
            match self.call(Command::Rollback, Instant::now() + grace, &|| false) {
                Ok(Ok(_)) => commitment = Commitment::RolledBack,
                Ok(Err(failure)) => {
                    cleanup.push(CleanupFailure {
                        phase: CleanupIssue::Rollback,
                        reason: failure.issue,
                    });
                    commitment = Commitment::Unknown;
                }
                Err(issue) => {
                    cleanup.push(CleanupFailure {
                        phase: CleanupIssue::Rollback,
                        reason: issue,
                    });
                    commitment = Commitment::Unknown;
                }
            }
        }
        let (reply, answer) = mpsc::sync_channel(1);
        // A thread that already ended has closed its connection.
        if self.commands.send(Command::Close(reply)).is_ok() {
            let closed = answer
                .recv_timeout(grace)
                .unwrap_or(Err(DatabaseIssue::Unavailable));
            if let Err(reason) = closed {
                cleanup.push(CleanupFailure {
                    phase: CleanupIssue::Close,
                    reason,
                });
            }
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        if let Some(ticket) = ticket {
            ticket.settle();
        }
        (commitment, cleanup)
    }
}

impl Drop for Session {
    /// Closing ends the thread, which rolls back an open transaction and closes the connection.
    fn drop(&mut self) {
        self.meter.stop.store(true, Ordering::Release);
        self.interrupt.interrupt();
        let (commands, _) = mpsc::channel();
        drop(std::mem::replace(&mut self.commands, commands));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The session thread: one command at a time; a query keeps its statement on this stack until
/// it is finished or abandoned.
fn serve(
    connection: Connection,
    commands: mpsc::Receiver<Command>,
    mode: Arc<AtomicU8>,
    meter: Arc<Meter>,
    // The name the host's tests inject faults by.
    #[cfg_attr(not(test), allow(unused_variables))] database: String,
) {
    let host = |sql: &str| -> rusqlite::Result<()> {
        mode.store(HOST, Ordering::Release);
        let result = connection.execute_batch(sql);
        mode.store(ORDINARY, Ordering::Release);
        result
    };
    let commitment = |connection: &Connection| {
        if connection.is_autocommit() {
            Commitment::Committed
        } else {
            Commitment::InTransaction
        }
    };
    let mut pending: Option<Command> = None;
    let mut close_reply = None;
    // A read-only transaction on a writing session holds `query_only` on until it ends.
    let mut narrowed = false;
    loop {
        let command = match pending.take() {
            Some(command) => command,
            None => match commands.recv() {
                Ok(command) => command,
                Err(_) => break,
            },
        };
        match command {
            Command::Execute(statement, reply) => {
                let operation = DatabaseOperation::Execute;
                let result = (|| {
                    let mut prepared = prepare(&connection, &statement, operation, &meter)?;
                    if prepared.column_count() > 0 {
                        return Err(DatabaseFailure::new(
                            operation,
                            DatabaseIssue::UnsupportedStatement,
                        ));
                    }
                    let writes = !prepared.readonly();
                    match prepared.raw_execute() {
                        Ok(changed) => Ok(CommandReceipt {
                            affected: writes.then_some(changed as u64),
                            commitment: commitment(&connection),
                        }),
                        Err(error) => {
                            let mut failed = failure(operation, &error, &meter);
                            failed.commitment = if connection.is_autocommit() {
                                Commitment::RolledBack
                            } else {
                                Commitment::Unknown
                            };
                            Err(failed)
                        }
                    }
                })();
                let _ = reply.send(result);
            }
            Command::Query(statement, limits, reply) => {
                let operation = DatabaseOperation::Query;
                let mut prepared = match prepare(&connection, &statement, operation, &meter) {
                    Ok(prepared) => prepared,
                    Err(error) => {
                        let _ = reply.send(Err(error));
                        continue;
                    }
                };
                let count = prepared.column_count();
                if count == 0 {
                    let _ = reply.send(Err(DatabaseFailure::new(
                        operation,
                        DatabaseIssue::UnsupportedStatement,
                    )));
                    continue;
                }
                if count > MAXIMUM_COLUMNS {
                    let _ = reply.send(Err(DatabaseFailure::new(
                        operation,
                        DatabaseIssue::LimitExceeded(DatabaseLimit::Columns),
                    )));
                    continue;
                }
                let columns: Vec<Column> = (0..count)
                    .map(|index| Column {
                        name: prepared
                            .column_name(index)
                            .map(|name| name.chars().take(MAXIMUM_COLUMN_NAME_BYTES).collect())
                            .unwrap_or_default(),
                        native_type: String::new(),
                    })
                    .collect();
                let _ = reply.send(Ok(()));
                let mut rows = prepared.raw_query();
                let mut delivered = 0u64;
                let mut result_bytes = 0u64;
                let mut ended = false;
                // The cursor's commands until it is finished or abandoned.
                while let Ok(command) = commands.recv() {
                    match command {
                        Command::Next(reply) => {
                            if ended {
                                let _ = reply.send(Ok(None));
                                continue;
                            }
                            let step = rows.next();
                            let answer = match step {
                                Ok(Some(found)) => row(found, &columns).and_then(|(row, bytes)| {
                                    delivered += 1;
                                    result_bytes += bytes as u64;
                                    if limits.rows.is_some_and(|maximum| delivered > maximum) {
                                        return Err(DatabaseFailure::new(
                                            DatabaseOperation::Next,
                                            DatabaseIssue::LimitExceeded(DatabaseLimit::Rows),
                                        ));
                                    }
                                    if limits
                                        .result_bytes
                                        .is_some_and(|maximum| result_bytes > maximum)
                                    {
                                        return Err(DatabaseFailure::new(
                                            DatabaseOperation::Next,
                                            DatabaseIssue::LimitExceeded(
                                                DatabaseLimit::ResultBytes,
                                            ),
                                        ));
                                    }
                                    if !meter.charge(bytes as u64) {
                                        return Err(DatabaseFailure::new(
                                            DatabaseOperation::Next,
                                            DatabaseIssue::LimitExceeded(DatabaseLimit::Work),
                                        ));
                                    }
                                    Ok(Some(row))
                                }),
                                Ok(None) => {
                                    ended = true;
                                    Ok(None)
                                }
                                Err(error) => Err(failure(DatabaseOperation::Next, &error, &meter)),
                            };
                            let answer = answer.map_err(|mut failed| {
                                failed.delivered_rows = delivered;
                                failed
                            });
                            let _ = reply.send(answer);
                        }
                        Command::Finish(reply) => {
                            let mut answer = Ok(());
                            while !ended {
                                match rows.next() {
                                    Ok(Some(found)) => match row(found, &columns) {
                                        Ok((_, bytes)) => {
                                            delivered += 1;
                                            result_bytes += bytes as u64;
                                            if limits
                                                .rows
                                                .is_some_and(|maximum| delivered > maximum)
                                                || limits
                                                    .result_bytes
                                                    .is_some_and(|maximum| result_bytes > maximum)
                                            {
                                                answer = Err(DatabaseIssue::LimitExceeded(
                                                    DatabaseLimit::Rows,
                                                ));
                                                break;
                                            }
                                        }
                                        Err(failed) => {
                                            answer = Err(failed.issue);
                                            break;
                                        }
                                    },
                                    Ok(None) => ended = true,
                                    Err(error) => {
                                        answer =
                                            Err(failure(DatabaseOperation::Finish, &error, &meter)
                                                .issue);
                                        break;
                                    }
                                }
                            }
                            let _ = reply.send(match answer {
                                Ok(()) => Ok(CommandReceipt {
                                    affected: None,
                                    commitment: commitment(&connection),
                                }),
                                Err(issue) => Err(DatabaseFailure {
                                    delivered_rows: delivered,
                                    commitment: Commitment::Unknown,
                                    ..DatabaseFailure::new(DatabaseOperation::Finish, issue)
                                }),
                            });
                            break;
                        }
                        // Any other command ends the cursor without completing its statement:
                        // the statement is finalized and the command runs as on an idle session.
                        other => {
                            drop(rows);
                            pending = Some(other);
                            break;
                        }
                    }
                }
            }
            Command::Begin(read_only, narrow, reply) => {
                let sql = if read_only {
                    "BEGIN DEFERRED"
                } else {
                    "BEGIN IMMEDIATE"
                };
                let result = if narrow {
                    host("PRAGMA query_only = ON").and_then(|()| {
                        host(sql).inspect_err(|_| {
                            let _ = host("PRAGMA query_only = OFF");
                        })
                    })
                } else {
                    host(sql)
                };
                narrowed = narrow && result.is_ok();
                let result =
                    result.map_err(|error| failure(DatabaseOperation::Begin, &error, &meter));
                let _ = reply.send(result);
            }
            Command::Commit(reply) => {
                let result = match host("COMMIT") {
                    Ok(()) if connection.is_autocommit() => Ok(CommandReceipt {
                        affected: None,
                        commitment: Commitment::Committed,
                    }),
                    Ok(()) => Err(DatabaseFailure {
                        commitment: Commitment::Unknown,
                        ..DatabaseFailure::new(
                            DatabaseOperation::Commit,
                            DatabaseIssue::Unavailable,
                        )
                    }),
                    // SQLite's autocommit state says what a failed COMMIT left: back in
                    // autocommit, the transaction was rolled back; otherwise it is still open and
                    // uncommitted, and settlement rolls it back.
                    Err(error) => {
                        let mut failed = failure(DatabaseOperation::Commit, &error, &meter);
                        failed.commitment = if connection.is_autocommit() {
                            Commitment::RolledBack
                        } else {
                            Commitment::InTransaction
                        };
                        Err(failed)
                    }
                };
                if narrowed && connection.is_autocommit() {
                    narrowed = host("PRAGMA query_only = OFF").is_err();
                }
                let _ = reply.send(result);
            }
            Command::Rollback(reply) => {
                // With no transaction open, SQLite already rolled it back.
                let rolled = if connection.is_autocommit() {
                    Ok(())
                } else {
                    host("ROLLBACK")
                };
                #[cfg(test)]
                let rolled = if faults::active(&database, faults::Fault::Rollback) {
                    Err(rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR),
                        None,
                    ))
                } else {
                    rolled
                };
                let result = match rolled {
                    Ok(()) => Ok(CommandReceipt {
                        affected: None,
                        commitment: Commitment::RolledBack,
                    }),
                    Err(error) => Err(DatabaseFailure {
                        commitment: Commitment::Unknown,
                        ..failure(DatabaseOperation::Rollback, &error, &meter)
                    }),
                };
                if narrowed && connection.is_autocommit() {
                    narrowed = host("PRAGMA query_only = OFF").is_err();
                }
                let _ = reply.send(result);
            }
            Command::Reset(reply) => {
                #[cfg(test)]
                let refused = faults::active(&database, faults::Fault::Reset);
                #[cfg(not(test))]
                let refused = false;
                let _ = reply.send(
                    !refused && !narrowed && connection.is_autocommit() && !connection.is_busy(),
                );
            }
            Command::Migrate(job) => {
                let mut migrator = Migrator {
                    connection: &connection,
                    mode: &mode,
                    meter: &meter,
                    #[cfg(test)]
                    database: &database,
                };
                job(&mut migrator);
            }
            Command::Next(reply) => {
                let _ = reply.send(Err(DatabaseFailure::new(
                    DatabaseOperation::Next,
                    DatabaseIssue::InvalidState,
                )));
            }
            Command::Finish(reply) => {
                let _ = reply.send(Err(DatabaseFailure::new(
                    DatabaseOperation::Finish,
                    DatabaseIssue::InvalidState,
                )));
            }
            Command::Close(reply) => {
                #[cfg(test)]
                if faults::active(&database, faults::Fault::Close) {
                    std::thread::sleep(Duration::from_secs(60));
                }
                close_reply = Some(reply);
                break;
            }
        }
    }
    // Closing, or the channel closed: roll back what is open and close the connection.
    if !connection.is_autocommit() {
        let _ = host("ROLLBACK");
    }
    let closed = connection
        .close()
        .map_err(|(_, error)| failure(DatabaseOperation::Close, &error, &meter).issue);
    if let Some(reply) = close_reply {
        let _ = reply.send(closed);
    }
}
