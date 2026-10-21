//! The database contract's values as the host exchanges them with the runtime.

/// A column type for a typed NULL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SqlType {
    Boolean,
    Integer,
    Decimal,
    Approximate,
    Characters,
    Binary,
}

/// A statement parameter. SQLite takes Integer, Approximate, Characters, Binary and their
/// typed NULLs; Boolean and Decimal are encoded by the application.
#[derive(Clone, Debug, PartialEq)]
pub enum Parameter {
    Null(SqlType),
    Boolean(bool),
    Integer(i64),
    /// A finite decimal as its exact text, such as `12.50`.
    Decimal(String),
    Approximate(f64),
    Characters(String),
    Binary(Vec<u8>),
}

/// A cell as a driver returns it.
#[derive(Clone, Debug, PartialEq)]
pub enum SqlValue {
    Null,
    Boolean(bool),
    Integer(i64),
    Decimal(String),
    Approximate(f64),
    Characters(String),
    Binary(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub native_type: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub columns: Vec<Column>,
    pub values: Vec<SqlValue>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Statement {
    pub sql: String,
    pub parameters: Vec<Parameter>,
}

/// What is known about whether a statement or transaction took effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Commitment {
    NotSubmitted,
    InTransaction,
    Committed,
    RolledBack,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandReceipt {
    pub affected: Option<u64>,
    pub commitment: Commitment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloseReceipt {
    pub reused: bool,
    pub transaction: Commitment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Isolation {
    ReadCommitted,
    RepeatableRead,
    Serializable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatabaseOperation {
    Acquire,
    Execute,
    Query,
    Next,
    Finish,
    Begin,
    Commit,
    Rollback,
    Release,
    Close,
    Abandon,
    Migrate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatabaseLimit {
    SqlBytes,
    Parameters,
    Columns,
    ValueBytes,
    RowBytes,
    Rows,
    ResultBytes,
    NativeBytes,
    Work,
    Pool,
    Migrations,
    /// A database grant's storage total.
    Storage,
}

/// Why a database operation failed. Cases with an index name the parameter or column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatabaseIssue {
    Denied,
    Unavailable,
    InvalidWait,
    WouldBlock,
    DeadlineExceeded,
    Cancelled,
    InvalidState,
    InvalidStatement,
    UnsupportedStatement,
    ParameterCount,
    ParameterType(usize),
    OutOfRange(usize),
    UnsupportedType(usize),
    InvalidEncoding(usize),
    LimitExceeded(DatabaseLimit),
    Busy,
    Conflict,
    Constraint,
    Authentication,
    Transport,
    Protocol,
    Storage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupIssue {
    Rollback,
    Reset,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CleanupFailure {
    pub phase: CleanupIssue,
    pub reason: DatabaseIssue,
}

/// A failure with its context: the operation, what is known of commitment, the rows delivered
/// before it, a safe symbolic code, and up to three cleanup failures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DatabaseFailure {
    pub issue: DatabaseIssue,
    pub operation: DatabaseOperation,
    pub commitment: Commitment,
    pub delivered_rows: u64,
    pub code: Option<String>,
    /// The byte of the statement's SQL text where SQLite located the error, when it gives one.
    pub sql_offset: Option<u64>,
    pub cleanup: Vec<CleanupFailure>,
}

impl DatabaseFailure {
    pub fn new(operation: DatabaseOperation, issue: DatabaseIssue) -> Self {
        Self {
            issue,
            operation,
            commitment: Commitment::NotSubmitted,
            delivered_rows: 0,
            code: None,
            sql_offset: None,
            cleanup: Vec::new(),
        }
    }
}

/// The contract's hard bounds.
pub const MAXIMUM_SQL_BYTES: usize = 65_536;
pub const MAXIMUM_PARAMETERS: usize = 256;
pub const MAXIMUM_COLUMNS: usize = 256;
pub const MAXIMUM_CELL_BYTES: usize = 1_048_576;
pub const MAXIMUM_ROW_BYTES: usize = 4_194_304;
pub const MAXIMUM_COLUMN_NAME_BYTES: usize = 1_024;
