//! Filesystem operations and ownership (Design 124).
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};
pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "root path",
        code: 328,
        parameters: &[],
        result: "RelativePath",
        effects: 0,
    },
    Operation {
        name: "child path",
        code: 329,
        parameters: &[("of", "RelativePath"), ("name", "String")],
        result: "Outcome<RelativePath,PathIssue>",
        effects: 0,
    },
    Operation {
        name: "parent path",
        code: 330,
        parameters: &[("of", "RelativePath")],
        result: "Option<RelativePath>",
        effects: 0,
    },
    Operation {
        name: "file name",
        code: 331,
        parameters: &[("of", "RelativePath")],
        result: "Option<String>",
        effects: 0,
    },
    Operation {
        name: "path segments",
        code: 332,
        parameters: &[("of", "RelativePath")],
        result: "List<String>",
        effects: 0,
    },
    Operation {
        name: "render path",
        code: 333,
        parameters: &[("value", "RelativePath")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "narrow file read",
        code: 334,
        parameters: &[("to", "RelativePath"), ("from", "FileRead")],
        result: "Outcome<FileRead,Rava.Files.FilesIssue>",
        effects: 1,
    },
    Operation {
        name: "narrow file write",
        code: 335,
        parameters: &[("to", "RelativePath"), ("from", "FileWrite")],
        result: "Outcome<FileWrite,Rava.Files.FilesIssue>",
        effects: 2,
    },
    Operation {
        name: "list directory",
        code: 336,
        parameters: &[("at", "RelativePath"), ("using", "FileRead")],
        result: "Outcome<List<Rava.Files.DirectoryEntry>,Rava.Files.FilesIssue>",
        effects: 1,
    },
    Operation {
        name: "walk directory",
        code: 337,
        parameters: &[
            ("at", "RelativePath"),
            ("depth", "Nat"),
            ("using", "FileRead"),
        ],
        result: "Outcome<List<Rava.Files.WalkEntry>,Rava.Files.FilesIssue>",
        effects: 1,
    },
    Operation {
        name: "file info",
        code: 338,
        parameters: &[("at", "RelativePath"), ("using", "FileRead")],
        result: "Outcome<Rava.Files.FileInfo,Rava.Files.FilesIssue>",
        effects: 1,
    },
    Operation {
        name: "directory snapshot",
        code: 339,
        parameters: &[
            ("at", "RelativePath"),
            ("depth", "Nat"),
            ("using", "FileRead"),
        ],
        result: "Outcome<Rava.Files.DirectorySnapshot,Rava.Files.FilesIssue>",
        effects: 1,
    },
    Operation {
        name: "snapshot changes",
        code: 340,
        parameters: &[
            ("from", "Rava.Files.DirectorySnapshot"),
            ("to", "Rava.Files.DirectorySnapshot"),
        ],
        result: "Outcome<List<Rava.Files.Change>,Rava.Files.FilesIssue>",
        effects: 0,
    },
    Operation {
        name: "open file reader",
        code: 341,
        parameters: &[("from", "RelativePath"), ("using", "FileRead")],
        result: "Outcome<Rava.IO.Reader<FileReadIssue,CloseIssue>,FileReadIssue>",
        effects: 1,
    },
    Operation {
        name: "create directory",
        code: 342,
        parameters: &[("at", "RelativePath"), ("using", "FileWrite")],
        result: "Outcome<Rava.Files.ChangeReceipt,Rava.Files.FilesIssue>",
        effects: 2,
    },
    Operation {
        name: "create directories",
        code: 343,
        parameters: &[("at", "RelativePath"), ("using", "FileWrite")],
        result: "Outcome<Rava.Files.ChangeReceipt,Rava.Files.FilesIssue>",
        effects: 2,
    },
    Operation {
        name: "remove file",
        code: 344,
        parameters: &[("at", "RelativePath"), ("using", "FileWrite")],
        result: "Outcome<Rava.Files.ChangeReceipt,Rava.Files.FilesIssue>",
        effects: 2,
    },
    Operation {
        name: "remove empty directory",
        code: 345,
        parameters: &[("at", "RelativePath"), ("using", "FileWrite")],
        result: "Outcome<Rava.Files.ChangeReceipt,Rava.Files.FilesIssue>",
        effects: 2,
    },
    Operation {
        name: "remove directory tree",
        code: 346,
        parameters: &[("at", "RelativePath"), ("using", "FileWrite")],
        result: "Outcome<Rava.Files.ChangeReceipt,Rava.Files.FilesIssue>",
        effects: 2,
    },
    Operation {
        name: "move path",
        code: 347,
        parameters: &[
            ("from", "RelativePath"),
            ("to", "RelativePath"),
            ("using", "FileWrite"),
        ],
        result: "Outcome<Rava.Files.ChangeReceipt,Rava.Files.FilesIssue>",
        effects: 2,
    },
    Operation {
        name: "open file writer",
        code: 348,
        parameters: &[("to", "RelativePath"), ("using", "FileWrite")],
        result: "Outcome<Rava.IO.Writer<FileWriteIssue,WriteReceipt,CloseIssue>,FileWriteIssue>",
        effects: 2,
    },
    Operation {
        name: "make temporary directory",
        code: 349,
        parameters: &[("inside", "RelativePath"), ("using", "FileWrite")],
        result: "Outcome<Rava.Files.TemporaryDirectory,Rava.Files.FilesIssue>",
        effects: 2,
    },
    Operation {
        name: "temporary path",
        code: 350,
        parameters: &[("of", "Rava.Files.TemporaryDirectory")],
        result: "RelativePath",
        effects: 0,
    },
    Operation {
        name: "finish temporary directory",
        code: 351,
        parameters: &[
            ("directory", "Rava.Files.TemporaryDirectory"),
            ("using", "FileWrite"),
        ],
        result: "Outcome<Rava.Files.ChangeReceipt,Rava.Files.FilesIssue>",
        effects: 2,
    },
    Operation {
        name: "narrow file read to file",
        code: 381,
        parameters: &[("to", "RelativePath"), ("from", "FileRead")],
        result: "Outcome<FileRead,Rava.Files.FilesIssue>",
        effects: 1,
    },
    Operation {
        name: "narrow file write to file",
        code: 382,
        parameters: &[("to", "RelativePath"), ("from", "FileWrite")],
        result: "Outcome<FileWrite,Rava.Files.FilesIssue>",
        effects: 2,
    },
    Operation {
        name: "restrict file read",
        code: 383,
        parameters: &[
            ("to", "List<Rava.Files.FileReadAction>"),
            ("from", "FileRead"),
        ],
        result: "Outcome<FileRead,Rava.Files.FilesIssue>",
        effects: 1,
    },
    Operation {
        name: "restrict file write",
        code: 384,
        parameters: &[
            ("to", "List<Rava.Files.FileWriteAction>"),
            ("from", "FileWrite"),
        ],
        result: "Outcome<FileWrite,Rava.Files.FilesIssue>",
        effects: 2,
    },
    Operation {
        name: "limit file read",
        code: 385,
        parameters: &[("to", "Nat"), ("from", "FileRead")],
        result: "Outcome<FileRead,Rava.Files.FilesIssue>",
        effects: 1,
    },
    Operation {
        name: "limit file write",
        code: 386,
        parameters: &[("to", "Nat"), ("from", "FileWrite")],
        result: "Outcome<FileWrite,Rava.Files.FilesIssue>",
        effects: 2,
    },
    Operation {
        name: "read from file",
        code: 394,
        parameters: &[
            ("from", "Rava.IO.Reader<FileReadIssue,CloseIssue>"),
            ("maximum", "Nat"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Option<Bytes>,Rava.IO.ReadFailure<FileReadIssue>>",
        effects: 1,
    },
    Operation {
        name: "write to file",
        code: 395,
        parameters: &[
            ("content", "Bytes"),
            (
                "to",
                "Rava.IO.Writer<FileWriteIssue,WriteReceipt,CloseIssue>",
            ),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.IO.WriteProgress,Rava.IO.WriteFailure<FileWriteIssue>>",
        effects: 2,
    },
    Operation {
        name: "flush file writer",
        code: 396,
        parameters: &[
            (
                "writer",
                "Rava.IO.Writer<FileWriteIssue,WriteReceipt,CloseIssue>",
            ),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<WriteReceipt,Rava.IO.FlushFailure<FileWriteIssue,WriteReceipt>>",
        effects: 2,
    },
    Operation {
        name: "close file reader",
        code: 397,
        parameters: &[("reader", "Rava.IO.Reader<FileReadIssue,CloseIssue>")],
        result: "Outcome<Unit,Rava.IO.CloseFailure<CloseIssue>>",
        effects: 1,
    },
    Operation {
        name: "close file writer",
        code: 398,
        parameters: &[(
            "writer",
            "Rava.IO.Writer<FileWriteIssue,WriteReceipt,CloseIssue>",
        )],
        result: "Outcome<Unit,Rava.IO.CloseFailure<CloseIssue>>",
        effects: 2,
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
        crate::standard::validate_pattern(schema, &Pattern::parse(pattern), *kind)?;
    }
    crate::standard::validate_pattern(schema, &Pattern::parse(operation.result), out)
}
