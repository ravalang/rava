//! Database operations: leases and cursors over a database grant, rows and their cells,
//! migrations, and narrowing of the grant. Every effectful operation uses the same ceiling.
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};

/// The role of `Rava.Database.DatabaseGrant`, a carrier of its grant's number.
pub const DATABASE_GRANT_ROLE: u8 = 59;

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "lease database",
        code: 418,
        parameters: &[
            ("using", "Rava.Database.DatabaseGrant"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.Database.Lease,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
        effects: 71,
    },
    Operation {
        name: "execute statement",
        code: 419,
        parameters: &[
            ("value", "Rava.Database.Statement"),
            ("in", "Rava.Database.Lease"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.Database.Executed,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
        effects: 71,
    },
    Operation {
        name: "query rows",
        code: 420,
        parameters: &[
            ("for", "Rava.Database.Statement"),
            ("in", "Rava.Database.Lease"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.Database.Cursor,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
        effects: 71,
    },
    Operation {
        name: "next row",
        code: 421,
        parameters: &[
            ("in", "Rava.Database.Cursor"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.Database.RowStep,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
        effects: 71,
    },
    Operation {
        name: "finish rows",
        code: 422,
        parameters: &[
            ("in", "Rava.Database.Cursor"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.Database.FinishedRows,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
        effects: 71,
    },
    Operation {
        name: "abandon rows",
        code: 423,
        parameters: &[
            ("in", "Rava.Database.Cursor"),
        ],
        result: "Outcome<Rava.Database.CloseReceipt,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
        effects: 71,
    },
    Operation {
        name: "begin transaction",
        code: 424,
        parameters: &[
            ("in", "Rava.Database.Lease"),
            ("options", "Rava.Database.TransactionOptions"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.Database.Lease,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
        effects: 71,
    },
    Operation {
        name: "commit transaction",
        code: 425,
        parameters: &[
            ("in", "Rava.Database.Lease"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.Database.Executed,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
        effects: 71,
    },
    Operation {
        name: "rollback transaction",
        code: 426,
        parameters: &[
            ("in", "Rava.Database.Lease"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.Database.Executed,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
        effects: 71,
    },
    Operation {
        name: "release database",
        code: 427,
        parameters: &[
            ("in", "Rava.Database.Lease"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.Database.CloseReceipt,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
        effects: 71,
    },
    Operation {
        name: "close database",
        code: 428,
        parameters: &[
            ("in", "Rava.Database.Lease"),
        ],
        result: "Outcome<Rava.Database.CloseReceipt,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
        effects: 71,
    },
    Operation {
        name: "column value",
        code: 429,
        parameters: &[
            ("at", "Index"),
            ("in", "Rava.Database.Row"),
        ],
        result: "Outcome<Rava.Database.SqlValue,Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>>",
        effects: 0,
    },
    Operation {
        name: "named column",
        code: 430,
        parameters: &[
            ("named", "String"),
            ("in", "Rava.Database.Row"),
        ],
        result: "Outcome<Option<Rava.Database.SqlValue>,Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>>",
        effects: 0,
    },
    Operation {
        name: "column integer",
        code: 431,
        parameters: &[
            ("from", "Rava.Database.SqlValue"),
        ],
        result: "Outcome<Int,Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>>",
        effects: 0,
    },
    Operation {
        name: "column string",
        code: 432,
        parameters: &[
            ("from", "Rava.Database.SqlValue"),
        ],
        result: "Outcome<String,Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>>",
        effects: 0,
    },
    Operation {
        name: "column bytes",
        code: 433,
        parameters: &[
            ("from", "Rava.Database.SqlValue"),
        ],
        result: "Outcome<Bytes,Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>>",
        effects: 0,
    },
    Operation {
        name: "column decimal",
        code: 434,
        parameters: &[
            ("from", "Rava.Database.SqlValue"),
        ],
        result: "Outcome<FiniteDecimal,Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>>",
        effects: 0,
    },
    Operation {
        name: "at database column",
        code: 435,
        parameters: &[
            ("at", "Index"),
            ("failure", "Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>"),
        ],
        result: "Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>",
        effects: 0,
    },
    Operation {
        name: "migration status",
        code: 436,
        parameters: &[
            ("for", "Rava.Database.MigrationPlan"),
            ("using", "Rava.Database.DatabaseGrant"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.Database.MigrationStatus,Rava.Failure.Failure<Rava.Database.MigrationIssue,Rava.Database.MigrationContext>>",
        effects: 71,
    },
    Operation {
        name: "apply migrations",
        code: 437,
        parameters: &[
            ("in", "Rava.Database.MigrationPlan"),
            ("using", "Rava.Database.DatabaseGrant"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.Database.MigrationReport,Rava.Failure.Failure<Rava.Database.MigrationIssue,Rava.Database.MigrationContext>>",
        effects: 71,
    },
    Operation {
        name: "select database",
        code: 438,
        parameters: &[
            ("named", "String"),
            ("create", "Bool"),
            ("from", "Rava.Database.DatabaseGrant"),
        ],
        result: "Outcome<Rava.Database.DatabaseGrant,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
        effects: 0,
    },
    Operation {
        name: "restrict database",
        code: 439,
        parameters: &[
            ("actions", "List<Rava.Database.DatabaseAction>"),
            ("from", "Rava.Database.DatabaseGrant"),
        ],
        result: "Outcome<Rava.Database.DatabaseGrant,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
        effects: 0,
    },
    Operation {
        name: "limit database storage",
        code: 440,
        parameters: &[
            ("to", "Nat"),
            ("from", "Rava.Database.DatabaseGrant"),
        ],
        result: "Outcome<Rava.Database.DatabaseGrant,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
        effects: 0,
    },
];

pub fn is_operation(code: u32) -> bool {
    (418..=440).contains(&code)
}

pub fn validate_operation<S: Schema>(
    schema: &S,
    code: u32,
    args: &[u32],
    out: u32,
) -> Result<(), VerificationError> {
    let operation = OPERATIONS
        .iter()
        .find(|operation| operation.code == code)
        .ok_or_else(|| err(V::UnknownCollectionOperation))?;
    if args.len() != operation.parameters.len() {
        return Err(err(V::CollectionArgumentCountMismatch));
    }
    for ((_, pattern), kind) in operation.parameters.iter().zip(args) {
        crate::standard::validate_pattern(schema, &Pattern::parse(pattern), *kind)?;
    }
    crate::standard::validate_pattern(schema, &Pattern::parse(operation.result), out)
}
