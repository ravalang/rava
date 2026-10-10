//! Closed contracts for the verified Rava.IO source (Design 63, sections 1 and
//! 4; Design 112, WP06 increment 3). A Deadline is a role-40 carrier holding
//! its host's monotonic clock domain and an instant in nanoseconds; it has no
//! equality and source can neither build nor read it.
use crate::resources::{Operation, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};

pub const DEADLINE_ROLE: u8 = 40;
/// The Clock effect's bit.
const CLOCK_EFFECT: u16 = 1 << 3;
/// Design 63's fixed ceilings: FileRead, Network, Console and State for
/// reads; FileWrite, Network, Console and State for writes.
pub const READ_EFFECTS: u16 = 1 | 1 << 2 | 1 << 5 | 1 << 6;
pub const WRITE_EFFECTS: u16 = 1 << 1 | 1 << 2 | 1 << 5 | 1 << 6;
/// The State effect's bit, which the test operations use.
const STATE_EFFECT: u16 = 1 << 6;

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "deadline after",
        code: 143,
        parameters: &[("duration", "Duration"), ("using", "Clock")],
        result: "Outcome<Rava.IO.Deadline,Rava.IO.DeadlineIssue>",
        effects: CLOCK_EFFECT,
    },
    Operation {
        name: "read bytes",
        code: 149,
        parameters: &[
            ("from", "Rava.IO.Reader<R,C>"),
            ("maximum", "Nat"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Option<Bytes>,Rava.IO.ReadFailure<R>>",
        effects: READ_EFFECTS,
    },
    Operation {
        name: "write bytes",
        code: 150,
        parameters: &[
            ("content", "Bytes"),
            ("to", "Rava.IO.Writer<W,F,C>"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.IO.WriteProgress,Rava.IO.WriteFailure<W>>",
        effects: WRITE_EFFECTS,
    },
    Operation {
        name: "flush writer",
        code: 151,
        parameters: &[
            ("writer", "Rava.IO.Writer<W,F,C>"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<F,Rava.IO.FlushFailure<W,F>>",
        effects: WRITE_EFFECTS,
    },
    Operation {
        name: "close reader",
        code: 152,
        parameters: &[("reader", "Rava.IO.Reader<R,C>")],
        result: "Outcome<Unit,Rava.IO.CloseFailure<C>>",
        effects: READ_EFFECTS,
    },
    Operation {
        name: "close writer",
        code: 153,
        parameters: &[("writer", "Rava.IO.Writer<W,F,C>")],
        result: "Outcome<Unit,Rava.IO.CloseFailure<C>>",
        effects: WRITE_EFFECTS,
    },
    Operation {
        name: "close connection",
        code: 154,
        parameters: &[("connection", "Rava.IO.Connection<R,W,F,C>")],
        result: "Rava.IO.ConnectionClose<C>",
        effects: READ_EFFECTS | WRITE_EFFECTS,
    },
];

/// The test registration's operations (Design 112, increment 5). Programs
/// reach them only when a compilation enables them, and they run only on a
/// host that installed the registration.
pub const TEST_OPERATIONS: &[Operation] = &[
    Operation {
        name: "memory reader",
        code: 155,
        parameters: &[
            ("content", "Bytes"),
            ("chunk", "Nat"),
            ("failing", "Option<Nat>"),
        ],
        result: "Rava.IO.Reader<String,String>",
        effects: STATE_EFFECT,
    },
    Operation {
        name: "memory pipe",
        code: 156,
        parameters: &[("capacity", "Nat"), ("chunk", "Nat")],
        result: "Rava.IO.Connection<String,String,String,String>",
        effects: STATE_EFFECT,
    },
    Operation {
        name: "revoke memory adapters",
        code: 157,
        parameters: &[],
        result: "Unit",
        effects: STATE_EFFECT,
    },
];

pub fn validate_operation<S: Schema>(
    schema: &S,
    code: u32,
    args: &[u32],
    out: u32,
) -> Result<(), VerificationError> {
    let operation = OPERATIONS
        .iter()
        .chain(TEST_OPERATIONS)
        .find(|operation| operation.code == code)
        .ok_or_else(|| err(V::UnknownCollectionOperation))?;
    crate::standard::validate_operation_patterns(schema, operation, args, out)
}
