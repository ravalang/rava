//! Console operations and application completion (Design 125).
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};
pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "standard input",
        code: 352,
        parameters: &[("using", "Console")],
        result: "Outcome<Rava.IO.Reader<Rava.Console.ConsoleIssue,Rava.Console.ConsoleIssue>,Rava.Console.ConsoleIssue>",
        effects: 32,
    },
    Operation {
        name: "standard output",
        code: 353,
        parameters: &[("using", "Console")],
        result: "Outcome<Rava.IO.Writer<Rava.Console.ConsoleIssue,Rava.Console.ConsoleReceipt,Rava.Console.ConsoleIssue>,Rava.Console.ConsoleIssue>",
        effects: 32,
    },
    Operation {
        name: "standard error",
        code: 354,
        parameters: &[("using", "Console")],
        result: "Outcome<Rava.IO.Writer<Rava.Console.ConsoleIssue,Rava.Console.ConsoleReceipt,Rava.Console.ConsoleIssue>,Rava.Console.ConsoleIssue>",
        effects: 32,
    },
    Operation {
        name: "terminal info",
        code: 355,
        parameters: &[("channel", "Rava.Console.Channel"), ("using", "Console")],
        result: "Outcome<Rava.Console.TerminalInfo,Rava.Console.ConsoleIssue>",
        effects: 32,
    },
    Operation {
        name: "render line",
        code: 356,
        parameters: &[
            ("value", "String"),
            ("style", "Rava.Console.Style"),
            ("presentation", "Rava.Console.Presentation"),
            ("profile", "Rava.Console.TerminalProfile"),
        ],
        result: "Rava.Console.RenderedLine",
        effects: 0,
    },
    Operation {
        name: "exit status",
        code: 357,
        parameters: &[("code", "Nat")],
        result: "Outcome<Rava.Console.ExitStatus,Rava.Console.ConsoleIssue>",
        effects: 0,
    },
    Operation {
        name: "limit console",
        code: 388,
        parameters: &[("to", "Nat"), ("from", "Console")],
        result: "Outcome<Console,Rava.Console.ConsoleIssue>",
        effects: 32,
    },
];

pub fn is_operation(code: u32) -> bool {
    OPERATIONS.iter().any(|operation| operation.code == code)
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
        if *pattern == "Console" {
            use rava_source::identity::{InlineType, ModuleIdentity, SymbolKind};
            let mismatch = || err(V::CollectionElementOrResultTypeMismatch);
            let identity = schema.nominal(*kind).ok_or_else(mismatch)?;
            if identity.declaration.module
                != (ModuleIdentity::Core {
                    catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
                })
                || identity.declaration.kind != SymbolKind::Builtin
                || identity.declaration.name != ["Console"]
                || !identity.arguments.is_empty()
                || !identity.public
            {
                return Err(mismatch());
            }
            if !matches!(schema.type_form(*kind),Some(InlineType::Named { declaration, arguments, opaque:true }) if declaration == &identity.declaration && arguments.is_empty())
            {
                return Err(mismatch());
            }
        }
        crate::standard::validate_pattern(schema, &Pattern::parse(pattern), *kind)?;
    }
    crate::standard::validate_pattern(schema, &Pattern::parse(operation.result), out)
}
