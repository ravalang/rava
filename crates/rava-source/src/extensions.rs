//! Design 61 section 7's host extension tables (Design 111, decision 6).
//!
//! Bundled domains register their grant kinds, resource kinds and host
//! operations here; the paired compiler, core, host and runtime read the same
//! compiled-in list. Design 112 registers `rava.io` and `rava.work` (WP06) and
//! `rava.security` (WP07). Tests exercise the
//! protocol with `test_extension`, which they pass explicitly and which is
//! never registered.

/// Whether a resource stays with the task that owns it or may be shared.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Affinity {
    TaskLocalExclusive,
    ImmutableShareable,
}

/// The events that release a resource's native storage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReleaseTrigger {
    ExplicitClose,
    ScopeExit,
    Fault,
    Cancel,
}

/// Whether a resource may cross a task boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Transfer {
    Reject,
    CheckedImmutableShare,
}

/// How an operation uses a resource argument.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResourceUsage {
    BorrowForCall,
    Consume,
}

/// A grant kind; every use revalidates it (`revocation: each-use`).
#[derive(Clone, Copy, Debug)]
pub struct GrantKind {
    pub nominal_type: &'static str,
    pub host_kind: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct ResourceKind {
    pub nominal_type: &'static str,
    pub owner: &'static str,
    pub affinity: Affinity,
    pub close_operation: &'static str,
    pub release_on: &'static [ReleaseTrigger],
    pub transfer: Transfer,
}

#[derive(Clone, Copy, Debug)]
pub struct GrantUse {
    pub parameter: u32,
    pub nominal_kind: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct ResourceUse {
    pub parameter: u32,
    pub nominal_kind: &'static str,
    pub usage: ResourceUsage,
}

#[derive(Clone, Copy, Debug)]
pub struct HostOperation {
    pub id: &'static str,
    /// Labelled parameter types, in order.
    pub parameters: &'static [(&'static str, &'static str)],
    pub result: &'static str,
    pub effects: &'static [&'static str],
    pub grant_uses: &'static [GrantUse],
    pub resource_uses: &'static [ResourceUse],
    pub commit_evidence: Option<&'static str>,
    pub settlement_evidence: &'static str,
    /// The digest of the operation's cancellation contract, which the
    /// extension carries in `contracts`.
    pub cancellation_contract: &'static str,
}

/// A contract text an operation names by digest.
#[derive(Clone, Copy, Debug)]
pub struct Contract {
    pub digest: &'static str,
    pub text: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct HostExtension {
    pub id: &'static str,
    pub version: u32,
    pub language_profile: &'static str,
    pub grant_kinds: &'static [GrantKind],
    pub resource_kinds: &'static [ResourceKind],
    pub host_operations: &'static [HostOperation],
    pub contracts: &'static [Contract],
    pub evidence_schema: &'static str,
}

impl HostExtension {
    pub fn grant_kind(&self, nominal_type: &str) -> Option<&GrantKind> {
        self.grant_kinds
            .iter()
            .find(|kind| kind.nominal_type == nominal_type)
    }
    pub fn resource_kind(&self, nominal_type: &str) -> Option<&ResourceKind> {
        self.resource_kinds
            .iter()
            .find(|kind| kind.nominal_type == nominal_type)
    }
    pub fn operation(&self, id: &str) -> Option<&HostOperation> {
        self.host_operations
            .iter()
            .find(|operation| operation.id == id)
    }
}

/// Every extension this toolchain registers.
pub fn registered() -> &'static [HostExtension] {
    REGISTERED
}

/// The registered grant kind of `nominal_type`, if an extension defines one.
pub fn grant_kind(nominal_type: &str) -> Option<&'static GrantKind> {
    registered()
        .iter()
        .find_map(|extension| extension.grant_kind(nominal_type))
}

static REGISTERED: &[HostExtension] = &[
    IO,
    WORK,
    SECURITY,
    FILES,
    CONSOLE,
    HTTP_CLIENT,
    HTTP_SERVER,
    DATABASE,
];

/// The registered resource kind of `nominal_type`, if an extension defines one.
pub fn resource_kind(nominal_type: &str) -> Option<&'static ResourceKind> {
    registered()
        .iter()
        .find_map(|extension| extension.resource_kind(nominal_type))
}

/// Whether `nominal_type` is a registered task-local exclusive resource kind,
/// which source ownership treats as affine (Design 112, increment 4).
pub fn affine(nominal_type: &str) -> bool {
    resource_kind(nominal_type).is_some_and(|kind| kind.affinity == Affinity::TaskLocalExclusive)
}

/// The registered operation `id` of the extension that owns `domain`, by the
/// standard module its kinds belong to.
pub fn operation(domain: &str, id: &str) -> Option<&'static HostOperation> {
    registered()
        .iter()
        .filter(|extension| {
            extension
                .resource_kinds
                .iter()
                .any(|kind| kind.owner == domain)
        })
        .find_map(|extension| extension.operation(id))
        // Rava.Console's, Rava.Files's and Rava.HttpClient's stream operations are registered
        // with the IO extension, which owns the Reader and Writer kinds they use.
        .or_else(|| {
            matches!(domain, "Rava.Console" | "Rava.Files" | "Rava.HttpClient")
                .then(|| IO.operation(id))
                .flatten()
        })
}

/// `rava.io` (Design 112, WP06): the selected environment grant, whose
/// operation `environment value` reads a host snapshot and opens no resource,
/// and the Reader and Writer resource kinds with their common operations
/// (Design 63 section 2). No release operation acquires a reader or writer.
pub const IO: HostExtension = HostExtension {
    id: "rava.io",
    version: 1,
    language_profile: "0.0.2",
    grant_kinds: &[GrantKind {
        nominal_type: "Rava.Environment.EnvironmentGrant",
        host_kind: "environment",
    }],
    resource_kinds: &[
        ResourceKind {
            nominal_type: "Rava.IO.Reader",
            owner: "Rava.IO",
            affinity: Affinity::TaskLocalExclusive,
            close_operation: "close reader",
            release_on: &[
                ReleaseTrigger::ExplicitClose,
                ReleaseTrigger::ScopeExit,
                ReleaseTrigger::Fault,
                ReleaseTrigger::Cancel,
            ],
            transfer: Transfer::Reject,
        },
        ResourceKind {
            nominal_type: "Rava.IO.Writer",
            owner: "Rava.IO",
            affinity: Affinity::TaskLocalExclusive,
            close_operation: "close writer",
            release_on: &[
                ReleaseTrigger::ExplicitClose,
                ReleaseTrigger::ScopeExit,
                ReleaseTrigger::Fault,
                ReleaseTrigger::Cancel,
            ],
            transfer: Transfer::Reject,
        },
    ],
    host_operations: &[
        HostOperation {
            id: "read bytes",
            parameters: &[
                ("from", "Rava.IO.Reader<R,C>"),
                ("maximum", "Nat"),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Option<Bytes>,Rava.IO.ReadFailure<R>>",
            effects: &["FileRead", "Network", "Console", "State"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Reader",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: Some("Rava.IO.ReadFailure"),
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::READ,
        },
        HostOperation {
            id: "write bytes",
            parameters: &[
                ("content", "Bytes"),
                ("to", "Rava.IO.Writer<W,F,C>"),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Rava.IO.WriteProgress,Rava.IO.WriteFailure<W>>",
            effects: &["FileWrite", "Network", "Console", "State"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 1,
                nominal_kind: "Rava.IO.Writer",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: Some("Rava.IO.WriteProgress"),
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::WRITE,
        },
        HostOperation {
            id: "flush writer",
            parameters: &[
                ("writer", "Rava.IO.Writer<W,F,C>"),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<F,Rava.IO.FlushFailure<W,F>>",
            effects: &["FileWrite", "Network", "Console", "State"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Writer",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: Some("F"),
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::FLUSH,
        },
        HostOperation {
            id: "close reader",
            parameters: &[("reader", "Rava.IO.Reader<R,C>")],
            result: "Outcome<Unit,Rava.IO.CloseFailure<C>>",
            effects: &["FileRead", "Network", "Console", "State"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Reader",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::CLOSE,
        },
        HostOperation {
            id: "close writer",
            parameters: &[("writer", "Rava.IO.Writer<W,F,C>")],
            result: "Outcome<Unit,Rava.IO.CloseFailure<C>>",
            effects: &["FileWrite", "Network", "Console", "State"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Writer",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::CLOSE,
        },
        HostOperation {
            id: "close connection",
            parameters: &[("connection", "Rava.IO.Connection<R,W,F,C>")],
            result: "Rava.IO.ConnectionClose<C>",
            effects: &["FileRead", "FileWrite", "Network", "Console", "State"],
            grant_uses: &[],
            resource_uses: &[
                ResourceUse {
                    parameter: 0,
                    nominal_kind: "Rava.IO.Reader",
                    usage: ResourceUsage::Consume,
                },
                ResourceUse {
                    parameter: 0,
                    nominal_kind: "Rava.IO.Writer",
                    usage: ResourceUsage::Consume,
                },
            ],
            commit_evidence: None,
            settlement_evidence: "Rava.IO.ConnectionClose",
            cancellation_contract: io_contracts::CLOSE,
        },
        // Rava.Console's and Rava.Files's stream operations: the same kernels on the shared
        // Reader and Writer kinds, each needing only its domain's effect.
        HostOperation {
            id: "read from console",
            parameters: &[
                (
                    "from",
                    "Rava.IO.Reader<Rava.Console.ConsoleIssue,Rava.Console.ConsoleIssue>",
                ),
                ("maximum", "Nat"),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Option<Bytes>,Rava.IO.ReadFailure<Rava.Console.ConsoleIssue>>",
            effects: &["Console"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Reader",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: Some("Rava.IO.ReadFailure"),
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::READ,
        },
        HostOperation {
            id: "write to console",
            parameters: &[
                ("content", "Bytes"),
                (
                    "to",
                    "Rava.IO.Writer<Rava.Console.ConsoleIssue,Rava.Console.ConsoleReceipt,Rava.Console.ConsoleIssue>",
                ),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Rava.IO.WriteProgress,Rava.IO.WriteFailure<Rava.Console.ConsoleIssue>>",
            effects: &["Console"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 1,
                nominal_kind: "Rava.IO.Writer",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: Some("Rava.IO.WriteProgress"),
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::WRITE,
        },
        HostOperation {
            id: "flush console writer",
            parameters: &[
                (
                    "writer",
                    "Rava.IO.Writer<Rava.Console.ConsoleIssue,Rava.Console.ConsoleReceipt,Rava.Console.ConsoleIssue>",
                ),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Rava.Console.ConsoleReceipt,Rava.IO.FlushFailure<Rava.Console.ConsoleIssue,Rava.Console.ConsoleReceipt>>",
            effects: &["Console"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Writer",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: Some("Rava.Console.ConsoleReceipt"),
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::FLUSH,
        },
        HostOperation {
            id: "close console reader",
            parameters: &[(
                "reader",
                "Rava.IO.Reader<Rava.Console.ConsoleIssue,Rava.Console.ConsoleIssue>",
            )],
            result: "Outcome<Unit,Rava.IO.CloseFailure<Rava.Console.ConsoleIssue>>",
            effects: &["Console"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Reader",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::CLOSE,
        },
        HostOperation {
            id: "close console writer",
            parameters: &[(
                "writer",
                "Rava.IO.Writer<Rava.Console.ConsoleIssue,Rava.Console.ConsoleReceipt,Rava.Console.ConsoleIssue>",
            )],
            result: "Outcome<Unit,Rava.IO.CloseFailure<Rava.Console.ConsoleIssue>>",
            effects: &["Console"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Writer",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::CLOSE,
        },
        HostOperation {
            id: "read from file",
            parameters: &[
                ("from", "Rava.IO.Reader<FileReadIssue,CloseIssue>"),
                ("maximum", "Nat"),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Option<Bytes>,Rava.IO.ReadFailure<FileReadIssue>>",
            effects: &["FileRead"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Reader",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: Some("Rava.IO.ReadFailure"),
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::READ,
        },
        HostOperation {
            id: "write to file",
            parameters: &[
                ("content", "Bytes"),
                (
                    "to",
                    "Rava.IO.Writer<FileWriteIssue,WriteReceipt,CloseIssue>",
                ),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Rava.IO.WriteProgress,Rava.IO.WriteFailure<FileWriteIssue>>",
            effects: &["FileWrite"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 1,
                nominal_kind: "Rava.IO.Writer",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: Some("Rava.IO.WriteProgress"),
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::WRITE,
        },
        HostOperation {
            id: "flush file writer",
            parameters: &[
                (
                    "writer",
                    "Rava.IO.Writer<FileWriteIssue,WriteReceipt,CloseIssue>",
                ),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<WriteReceipt,Rava.IO.FlushFailure<FileWriteIssue,WriteReceipt>>",
            effects: &["FileWrite"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Writer",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: Some("WriteReceipt"),
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::FLUSH,
        },
        HostOperation {
            id: "close file reader",
            parameters: &[("reader", "Rava.IO.Reader<FileReadIssue,CloseIssue>")],
            result: "Outcome<Unit,Rava.IO.CloseFailure<CloseIssue>>",
            effects: &["FileRead"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Reader",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::CLOSE,
        },
        HostOperation {
            id: "close file writer",
            parameters: &[(
                "writer",
                "Rava.IO.Writer<FileWriteIssue,WriteReceipt,CloseIssue>",
            )],
            result: "Outcome<Unit,Rava.IO.CloseFailure<CloseIssue>>",
            effects: &["FileWrite"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Writer",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::CLOSE,
        },
        // Rava.HttpClient's stream operations: the same kernels on the shared Reader and Writer
        // kinds, needing only Network. Finishing or abandoning an upload consumes its writer.
        HostOperation {
            id: "read from response",
            parameters: &[
                (
                    "from",
                    "Rava.IO.Reader<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpIssue>",
                ),
                ("maximum", "Nat"),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Option<Bytes>,Rava.IO.ReadFailure<Rava.HttpClient.HttpIssue>>",
            effects: &["Network"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Reader",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: Some("Rava.IO.ReadFailure"),
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::READ,
        },
        HostOperation {
            id: "close response reader",
            parameters: &[(
                "reader",
                "Rava.IO.Reader<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpIssue>",
            )],
            result: "Outcome<Unit,Rava.IO.CloseFailure<Rava.HttpClient.HttpIssue>>",
            effects: &["Network"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Reader",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::CLOSE,
        },
        HostOperation {
            id: "write to upload",
            parameters: &[
                ("content", "Bytes"),
                (
                    "to",
                    "Rava.IO.Writer<Rava.HttpClient.HttpIssue,Rava.HttpClient.UploadReceipt,Rava.HttpClient.HttpIssue>",
                ),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Rava.IO.WriteProgress,Rava.IO.WriteFailure<Rava.HttpClient.HttpIssue>>",
            effects: &["Network"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 1,
                nominal_kind: "Rava.IO.Writer",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: Some("Rava.IO.WriteProgress"),
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::WRITE,
        },
        HostOperation {
            id: "flush upload",
            parameters: &[
                (
                    "writer",
                    "Rava.IO.Writer<Rava.HttpClient.HttpIssue,Rava.HttpClient.UploadReceipt,Rava.HttpClient.HttpIssue>",
                ),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Rava.HttpClient.UploadReceipt,Rava.IO.FlushFailure<Rava.HttpClient.HttpIssue,Rava.HttpClient.UploadReceipt>>",
            effects: &["Network"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Writer",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: Some("Rava.HttpClient.UploadReceipt"),
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::FLUSH,
        },
        HostOperation {
            id: "finish upload",
            parameters: &[
                ("upload", "Rava.HttpClient.Upload"),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Rava.HttpClient.StreamedResponse,Rava.Failure.Failure<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpContext>>",
            effects: &["Network"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Writer",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: Some("Rava.HttpClient.HttpContext"),
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::FINISH_UPLOAD,
        },
        HostOperation {
            id: "abandon upload",
            parameters: &[("upload", "Rava.HttpClient.Upload")],
            result: "Outcome<Unit,Rava.IO.CloseFailure<Rava.HttpClient.HttpIssue>>",
            effects: &["Network"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.IO.Writer",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.IO.CloseFailure",
            cancellation_contract: io_contracts::CLOSE,
        },
    ],
    contracts: &[
        Contract {
            digest: io_contracts::READ,
            text: "Cancellation or expiry before external admission reads nothing; bytes obtained before a stop are returned with it and are never read again.",
        },
        Contract {
            digest: io_contracts::WRITE,
            text: "Cancellation or expiry before external admission accepts nothing; a write that stops reports its accepted prefix and uncertain interval.",
        },
        Contract {
            digest: io_contracts::FLUSH,
            text: "A flush that stops keeps any receipt it established; it never invents a receipt from the absence of an error.",
        },
        Contract {
            digest: io_contracts::CLOSE,
            text: "Closing is admitted during cancellation and revocation; it waits for running work, never flushes and releases the resource once.",
        },
        Contract {
            digest: io_contracts::FINISH_UPLOAD,
            text: "Finishing an upload consumes it on every result; cancellation or expiry while the response is awaited abandons the request, whose commitment is then unknown.",
        },
    ],
    evidence_schema: "rava.io.evidence/1",
};

/// SHA-256 digests of `DATABASE`'s cancellation contract texts.
mod database_contracts {
    pub const OPERATION: &str = "76ec65ce7819e07f7eca9443157ce7191d5f3f07f231565de71df8028b420fd7";
    pub const CLOSE: &str = "11ee7d26f4d91dcdc9a448854eaef33a270af5fca957a4bfe2d080452f2ddf0c";
}

/// SHA-256 digests of `IO`'s cancellation contract texts.
mod io_contracts {
    pub const READ: &str = "ed02e687ee47d190ac5f6e8b9aff1e0f1c715d342247608e8e05e3f1416f9f97";
    pub const WRITE: &str = "21cec38fc5e71d3d1022996632a580fa089ad15bcdc3efb98f83a7c650c7c8f0";
    pub const FLUSH: &str = "512c4c4438eae6b183483674c86f84ef34aab3a0e31e0be9a730466671825f69";
    pub const CLOSE: &str = "be255a640d400b2c6f8f092f82b16303ef601464c486517e37329f66b3ba9dce";
    pub const FINISH_UPLOAD: &str =
        "520afe924643ac6867aa7431c2a2dc5b37a20113e4e33e460a2bd47d85791df1";
}

/// The test registration's grant kind for memory readers and writers
/// (Design 112, increment 5). Test hosts install it beside the registered
/// extensions; no build registers it.
pub mod test_io {
    use super::*;

    pub const EXTENSION: HostExtension = HostExtension {
        id: "rava.test.io",
        version: 1,
        language_profile: "0.0.2",
        grant_kinds: &[GrantKind {
            nominal_type: "Rava.IO.TestAdapters",
            host_kind: "test-io",
        }],
        resource_kinds: &[],
        host_operations: &[],
        contracts: &[],
        evidence_schema: "rava.test.io.evidence/1",
    };

    /// The registered extensions with the test registration's grant kind.
    pub static WITH_REGISTERED: [HostExtension; 9] = [
        IO,
        WORK,
        SECURITY,
        FILES,
        CONSOLE,
        HTTP_CLIENT,
        HTTP_SERVER,
        DATABASE,
        EXTENSION,
    ];
}

/// `rava.work` (Design 112, WP06 increment 4; Design 63 sections 5 and 6):
/// scoped workers and their bounded channels. Ports is task-local exclusive;
/// sending, receiving and finishing borrow it, closing consumes it.
pub const WORK: HostExtension = HostExtension {
    id: "rava.work",
    version: 1,
    language_profile: "0.0.2",
    grant_kinds: &[],
    resource_kinds: &[ResourceKind {
        nominal_type: "Rava.Work.Ports",
        owner: "Rava.Work",
        affinity: Affinity::TaskLocalExclusive,
        close_operation: "close ports",
        release_on: &[
            ReleaseTrigger::ExplicitClose,
            ReleaseTrigger::ScopeExit,
            ReleaseTrigger::Fault,
            ReleaseTrigger::Cancel,
        ],
        transfer: Transfer::Reject,
    }],
    host_operations: &[
        HostOperation {
            id: "run workers",
            parameters: &[
                ("in", "List<Rava.Work.WorkerPlan<I,T,E>>"),
                ("channels", "List<Rava.Work.ChannelPlan>"),
                ("maximum", "Nat"),
                ("wait", "Rava.IO.Wait"),
                ("using", "TaskAuthority"),
            ],
            result: "Outcome<Rava.Work.WorkReport<T,E>,Rava.Work.WorkFailure<T,E>>",
            effects: &[
                "FileRead",
                "FileWrite",
                "Network",
                "Clock",
                "Random",
                "Console",
                "State",
                "Task",
                "Environment",
                "Secret",
            ],
            grant_uses: &[],
            resource_uses: &[],
            commit_evidence: None,
            settlement_evidence: "Rava.Work.WorkReport",
            cancellation_contract: work_contracts::RUN,
        },
        HostOperation {
            id: "send item",
            parameters: &[
                ("value", "I"),
                ("to", "String"),
                ("using", "Rava.Work.Ports<I>"),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Rava.Work.SendReceipt,Rava.Work.ChannelIssue>",
            effects: &["Task"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 2,
                nominal_kind: "Rava.Work.Ports",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: Some("Rava.Work.SendReceipt"),
            settlement_evidence: "Rava.Work.PortCloseReceipt",
            cancellation_contract: work_contracts::SEND,
        },
        HostOperation {
            id: "receive item",
            parameters: &[
                ("from", "String"),
                ("using", "Rava.Work.Ports<I>"),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Option<I>,Rava.Work.ChannelIssue>",
            effects: &["Task"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 1,
                nominal_kind: "Rava.Work.Ports",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Work.PortCloseReceipt",
            cancellation_contract: work_contracts::RECEIVE,
        },
        HostOperation {
            id: "finish sending",
            parameters: &[("on", "String"), ("using", "Rava.Work.Ports<I>")],
            result: "Outcome<Unit,Rava.Work.ChannelIssue>",
            effects: &["Task"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 1,
                nominal_kind: "Rava.Work.Ports",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Work.PortCloseReceipt",
            cancellation_contract: work_contracts::FINISH,
        },
        HostOperation {
            id: "close ports",
            parameters: &[("ports", "Rava.Work.Ports<I>")],
            result: "Rava.Work.PortCloseReceipt",
            effects: &["Task"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Work.Ports",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: Some("Rava.Work.PortCloseReceipt"),
            settlement_evidence: "Rava.Work.PortCloseReceipt",
            cancellation_contract: work_contracts::CLOSE,
        },
    ],
    contracts: &[
        Contract {
            digest: work_contracts::RUN,
            text: "Cancellation, revocation or the scope deadline closes admission and cancels active workers; the scope returns only after every admitted worker joined and every queue is released.",
        },
        Contract {
            digest: work_contracts::SEND,
            text: "Cancellation or expiry before publication returns its reason and enqueues nothing; a published message keeps its receipt even if cancellation races with its return.",
        },
        Contract {
            digest: work_contracts::RECEIVE,
            text: "Cancellation or expiry before removal leaves the queue unchanged; a removed message is delivered or counted as discarded exactly once.",
        },
        Contract {
            digest: work_contracts::FINISH,
            text: "Finishing a send direction is admitted during cancellation and revocation, is idempotent and never waits.",
        },
        Contract {
            digest: work_contracts::CLOSE,
            text: "Closing is admitted during cancellation and revocation; it finishes every send direction, closes every receive direction and never waits.",
        },
    ],
    evidence_schema: "rava.work.evidence/1",
};

/// SHA-256 digests of `WORK`'s cancellation contract texts.
mod work_contracts {
    pub const RUN: &str = "0e237876285eef0262cedbb276d3ca2ece7324c4a88178bfbc2855c5df84af5a";
    pub const SEND: &str = "6d6fe7b87cfe7d50c10c6d2adceaa02842e9492f01c9f690d171255552096482";
    pub const RECEIVE: &str = "6676df93bd94bf4f933c54615ce8707dd87f172938438f1021b7a023b086caa5";
    pub const FINISH: &str = "9e07f984fe6a3bf88d212eea841a8243e1a4d7f68c4e46bbcf9a685e0f294797";
    pub const CLOSE: &str = "9e82962d2d87c233e64a7d49ee36922878c4b5ca25ffcc36ecbe98d8fcb58395";
}

/// `rava.security` (Design 112, WP07 increment 7; Design 64 sections 1, 3
/// and 6): the entropy, secret and secret-export grants, and the four secret
/// resources. Every operation that takes a secret or key borrows it for the
/// call, except its destroy operation, which consumes it.
pub const SECURITY: HostExtension = HostExtension {
    id: "rava.security",
    version: 1,
    language_profile: "0.0.2",
    grant_kinds: &[
        GrantKind {
            nominal_type: "Rava.Security.EntropyGrant",
            host_kind: "entropy",
        },
        GrantKind {
            nominal_type: "Rava.Security.SecretGrant",
            host_kind: "secret",
        },
        GrantKind {
            nominal_type: "Rava.Security.SecretExportGrant",
            host_kind: "secret-export",
        },
    ],
    resource_kinds: &[
        ResourceKind {
            nominal_type: "Rava.Security.Secret",
            owner: "Rava.Security",
            affinity: Affinity::TaskLocalExclusive,
            close_operation: "destroy secret",
            release_on: &[
                ReleaseTrigger::ExplicitClose,
                ReleaseTrigger::ScopeExit,
                ReleaseTrigger::Fault,
                ReleaseTrigger::Cancel,
            ],
            transfer: Transfer::Reject,
        },
        ResourceKind {
            nominal_type: "Rava.Security.EncryptionKey",
            owner: "Rava.Security",
            affinity: Affinity::TaskLocalExclusive,
            close_operation: "destroy encryption key",
            release_on: &[
                ReleaseTrigger::ExplicitClose,
                ReleaseTrigger::ScopeExit,
                ReleaseTrigger::Fault,
                ReleaseTrigger::Cancel,
            ],
            transfer: Transfer::Reject,
        },
        ResourceKind {
            nominal_type: "Rava.Security.AuthenticationKey",
            owner: "Rava.Security",
            affinity: Affinity::TaskLocalExclusive,
            close_operation: "destroy authentication key",
            release_on: &[
                ReleaseTrigger::ExplicitClose,
                ReleaseTrigger::ScopeExit,
                ReleaseTrigger::Fault,
                ReleaseTrigger::Cancel,
            ],
            transfer: Transfer::Reject,
        },
        ResourceKind {
            nominal_type: "Rava.Security.SigningKey",
            owner: "Rava.Security",
            affinity: Affinity::TaskLocalExclusive,
            close_operation: "destroy signing key",
            release_on: &[
                ReleaseTrigger::ExplicitClose,
                ReleaseTrigger::ScopeExit,
                ReleaseTrigger::Fault,
                ReleaseTrigger::Cancel,
            ],
            transfer: Transfer::Reject,
        },
    ],
    host_operations: &[
        HostOperation {
            id: "verification key",
            parameters: &[("for", "Rava.Security.SigningKey")],
            result: "Outcome<Rava.Security.VerificationKey,Rava.Security.SecurityIssue>",
            effects: &["Secret"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Security.SigningKey",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Security.SecurityIssue",
            cancellation_contract: security_contracts::USE,
        },
        HostOperation {
            id: "authenticate bytes",
            parameters: &[
                ("content", "Bytes"),
                ("context", "Bytes"),
                ("using", "Rava.Security.AuthenticationKey"),
            ],
            result: "Outcome<Rava.Security.Authenticator,Rava.Security.SecurityIssue>",
            effects: &["Secret"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 2,
                nominal_kind: "Rava.Security.AuthenticationKey",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Security.SecurityIssue",
            cancellation_contract: security_contracts::USE,
        },
        HostOperation {
            id: "verify authenticator",
            parameters: &[
                ("value", "Rava.Security.Authenticator"),
                ("for", "Bytes"),
                ("context", "Bytes"),
                ("using", "Rava.Security.AuthenticationKey"),
            ],
            result: "Outcome<Bool,Rava.Security.SecurityIssue>",
            effects: &["Secret"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 3,
                nominal_kind: "Rava.Security.AuthenticationKey",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Security.SecurityIssue",
            cancellation_contract: security_contracts::USE,
        },
        HostOperation {
            id: "sign bytes",
            parameters: &[
                ("content", "Bytes"),
                ("context", "Bytes"),
                ("using", "Rava.Security.SigningKey"),
            ],
            result: "Outcome<Rava.Security.Signature,Rava.Security.SecurityIssue>",
            effects: &["Secret"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 2,
                nominal_kind: "Rava.Security.SigningKey",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Security.SecurityIssue",
            cancellation_contract: security_contracts::USE,
        },
        HostOperation {
            id: "seal bytes",
            parameters: &[
                ("content", "Bytes"),
                ("context", "Bytes"),
                ("using", "Rava.Security.EncryptionKey"),
                ("entropy", "Rava.Security.EntropyGrant"),
            ],
            result: "Outcome<Rava.Security.SealedBytes,Rava.Security.SecurityIssue>",
            effects: &["Secret", "Random"],
            grant_uses: &[GrantUse {
                parameter: 3,
                nominal_kind: "Rava.Security.EntropyGrant",
            }],
            resource_uses: &[ResourceUse {
                parameter: 2,
                nominal_kind: "Rava.Security.EncryptionKey",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Security.SecurityIssue",
            cancellation_contract: security_contracts::USE,
        },
        HostOperation {
            id: "open bytes",
            parameters: &[
                ("from", "Rava.Security.SealedBytes"),
                ("context", "Bytes"),
                ("using", "Rava.Security.EncryptionKey"),
            ],
            result: "Outcome<Bytes,Rava.Security.SecurityIssue>",
            effects: &["Secret"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 2,
                nominal_kind: "Rava.Security.EncryptionKey",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Security.SecurityIssue",
            cancellation_contract: security_contracts::USE,
        },
        HostOperation {
            id: "password record",
            parameters: &[
                ("for", "Rava.Security.Secret"),
                ("entropy", "Rava.Security.EntropyGrant"),
            ],
            result: "Outcome<Rava.Security.PasswordRecord,Rava.Security.SecurityIssue>",
            effects: &["Secret", "Random"],
            grant_uses: &[GrantUse {
                parameter: 1,
                nominal_kind: "Rava.Security.EntropyGrant",
            }],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Security.Secret",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Security.SecurityIssue",
            cancellation_contract: security_contracts::USE,
        },
        HostOperation {
            id: "verify password",
            parameters: &[
                ("value", "Rava.Security.Secret"),
                ("against", "Rava.Security.PasswordRecord"),
            ],
            result: "Outcome<Bool,Rava.Security.SecurityIssue>",
            effects: &["Secret"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Security.Secret",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Security.SecurityIssue",
            cancellation_contract: security_contracts::USE,
        },
        HostOperation {
            id: "export secret",
            parameters: &[
                ("value", "Rava.Security.Secret"),
                ("using", "Rava.Security.SecretExportGrant"),
            ],
            result: "Outcome<Bytes,Rava.Security.SecretIssue>",
            effects: &["Secret"],
            grant_uses: &[GrantUse {
                parameter: 1,
                nominal_kind: "Rava.Security.SecretExportGrant",
            }],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Security.Secret",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Security.SecurityIssue",
            cancellation_contract: security_contracts::EXPORT,
        },
        HostOperation {
            id: "export encryption key",
            parameters: &[
                ("value", "Rava.Security.EncryptionKey"),
                ("using", "Rava.Security.SecretExportGrant"),
            ],
            result: "Outcome<Bytes,Rava.Security.SecretIssue>",
            effects: &["Secret"],
            grant_uses: &[GrantUse {
                parameter: 1,
                nominal_kind: "Rava.Security.SecretExportGrant",
            }],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Security.EncryptionKey",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Security.SecurityIssue",
            cancellation_contract: security_contracts::EXPORT,
        },
        HostOperation {
            id: "export authentication key",
            parameters: &[
                ("value", "Rava.Security.AuthenticationKey"),
                ("using", "Rava.Security.SecretExportGrant"),
            ],
            result: "Outcome<Bytes,Rava.Security.SecretIssue>",
            effects: &["Secret"],
            grant_uses: &[GrantUse {
                parameter: 1,
                nominal_kind: "Rava.Security.SecretExportGrant",
            }],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Security.AuthenticationKey",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Security.SecurityIssue",
            cancellation_contract: security_contracts::EXPORT,
        },
        HostOperation {
            id: "export signing key",
            parameters: &[
                ("value", "Rava.Security.SigningKey"),
                ("using", "Rava.Security.SecretExportGrant"),
            ],
            result: "Outcome<Bytes,Rava.Security.SecretIssue>",
            effects: &["Secret"],
            grant_uses: &[GrantUse {
                parameter: 1,
                nominal_kind: "Rava.Security.SecretExportGrant",
            }],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Security.SigningKey",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Security.SecurityIssue",
            cancellation_contract: security_contracts::EXPORT,
        },
        HostOperation {
            id: "destroy secret",
            parameters: &[("value", "Rava.Security.Secret")],
            result: "Unit",
            effects: &["Secret"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Security.Secret",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Security.SecurityIssue",
            cancellation_contract: security_contracts::DESTROY,
        },
        HostOperation {
            id: "destroy encryption key",
            parameters: &[("value", "Rava.Security.EncryptionKey")],
            result: "Unit",
            effects: &["Secret"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Security.EncryptionKey",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Security.SecurityIssue",
            cancellation_contract: security_contracts::DESTROY,
        },
        HostOperation {
            id: "destroy authentication key",
            parameters: &[("value", "Rava.Security.AuthenticationKey")],
            result: "Unit",
            effects: &["Secret"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Security.AuthenticationKey",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Security.SecurityIssue",
            cancellation_contract: security_contracts::DESTROY,
        },
        HostOperation {
            id: "destroy signing key",
            parameters: &[("value", "Rava.Security.SigningKey")],
            result: "Unit",
            effects: &["Secret"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Security.SigningKey",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Security.SecurityIssue",
            cancellation_contract: security_contracts::DESTROY,
        },
    ],
    contracts: &[
        Contract {
            digest: security_contracts::USE,
            text: "Cancellation and revocation are checked before entry and before publication; an indivisible backend call finishes, its scratch is wiped and an unpublished result is discarded, while spent quota stays spent.",
        },
        Contract {
            digest: security_contracts::EXPORT,
            text: "Cancellation and revocation are checked before entry and before publication; unpublished bytes are wiped, while spent quota stays spent.",
        },
        Contract {
            digest: security_contracts::DESTROY,
            text: "Destroying is admitted during cancellation and after revocation; it waits for the resource's running call, wipes its payload and releases it once.",
        },
    ],
    evidence_schema: "rava.security.evidence/1",
};

/// SHA-256 digests of `SECURITY`'s cancellation contract texts.
mod security_contracts {
    pub const USE: &str = "c52ab98068334eed3a57a23a60f2b5b25481ce0976481e474fa687f89b0f4448";
    pub const EXPORT: &str = "3f2ead173f60efc34375eb1f9a1fe50d79ea1db4ca26b574f8c171515c9bb14c";
    pub const DESTROY: &str = "3df6a3d835ee31aa05d46662416c9b9f3c273d07ed22b5363bc7efa38742034a";
}

/// A registry the toolchain must not build with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RegistrationError(pub String);

/// Check a registry against the selected language profile's effects (Design
/// 61 N19): ids, kinds and operations are unique; operations use only their
/// extension's kinds and the profile's effects; every resource kind closes
/// through a consuming operation of its own extension; and every
/// cancellation contract is present.
pub fn validate(extensions: &[HostExtension], effects: &[&str]) -> Result<(), RegistrationError> {
    let refuse = |detail: String| Err(RegistrationError(detail));
    let mut ids = Vec::new();
    let mut kinds = Vec::new();
    for extension in extensions {
        if extension.id.is_empty() || ids.contains(&extension.id) {
            return refuse(format!(
                "extension id `{}` is empty or repeated",
                extension.id
            ));
        }
        ids.push(extension.id);
        for kind in extension
            .grant_kinds
            .iter()
            .map(|kind| kind.nominal_type)
            .chain(
                extension
                    .resource_kinds
                    .iter()
                    .map(|kind| kind.nominal_type),
            )
        {
            if kind.is_empty() || kinds.contains(&kind) {
                return refuse(format!("kind `{kind}` is empty or repeated"));
            }
            kinds.push(kind);
        }
        let mut operations = Vec::new();
        for operation in extension.host_operations {
            if operation.id.is_empty() || operations.contains(&operation.id) {
                return refuse(format!(
                    "operation `{}` of `{}` is empty or repeated",
                    operation.id, extension.id
                ));
            }
            operations.push(operation.id);
            if let Some(effect) = operation
                .effects
                .iter()
                .find(|effect| !effects.contains(effect))
            {
                return refuse(format!(
                    "operation `{}` uses effect `{effect}`, which the language profile does not have",
                    operation.id
                ));
            }
            for usage in operation.grant_uses {
                if extension.grant_kind(usage.nominal_kind).is_none()
                    || usage.parameter as usize >= operation.parameters.len()
                {
                    return refuse(format!(
                        "operation `{}` uses grant kind `{}`, which its extension does not define at that parameter",
                        operation.id, usage.nominal_kind
                    ));
                }
            }
            for usage in operation.resource_uses {
                if extension.resource_kind(usage.nominal_kind).is_none()
                    || usage.parameter as usize >= operation.parameters.len()
                {
                    return refuse(format!(
                        "operation `{}` uses resource kind `{}`, which its extension does not define at that parameter",
                        operation.id, usage.nominal_kind
                    ));
                }
            }
            if !extension
                .contracts
                .iter()
                .any(|contract| contract.digest == operation.cancellation_contract)
            {
                return refuse(format!(
                    "operation `{}` names cancellation contract {}, which `{}` does not carry",
                    operation.id, operation.cancellation_contract, extension.id
                ));
            }
        }
        for kind in extension.resource_kinds {
            let closes = extension
                .operation(kind.close_operation)
                .is_some_and(|operation| {
                    operation.resource_uses.iter().any(|usage| {
                        usage.nominal_kind == kind.nominal_type
                            && usage.usage == ResourceUsage::Consume
                    })
                });
            if !closes {
                return refuse(format!(
                    "resource kind `{}` closes through `{}`, which is not an operation of `{}` consuming it",
                    kind.nominal_type, kind.close_operation, extension.id
                ));
            }
            if kind.release_on.is_empty() {
                return refuse(format!(
                    "resource kind `{}` names no release trigger",
                    kind.nominal_type
                ));
            }
            if kind.transfer == Transfer::CheckedImmutableShare
                && kind.affinity == Affinity::TaskLocalExclusive
            {
                return refuse(format!(
                    "task-local-exclusive resource kind `{}` cannot be shared",
                    kind.nominal_type
                ));
            }
        }
    }
    Ok(())
}

/// The test-only extension (Design 111, implementation notes): one grant
/// kind and one task-local-exclusive resource kind. Tests pass it explicitly;
/// no build registers it.
pub mod test_extension {
    use super::*;

    pub const CANCELLATION: &str =
        "8a1f6b1c0d1e5f2a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809102";

    pub const EXTENSION: HostExtension = HostExtension {
        id: "rava.test",
        version: 1,
        language_profile: "0.0.1",
        grant_kinds: &[GrantKind {
            nominal_type: "TestGrant",
            host_kind: "test-grant",
        }],
        resource_kinds: &[ResourceKind {
            nominal_type: "TestChannel",
            owner: "Rava.Test",
            affinity: Affinity::TaskLocalExclusive,
            close_operation: "close channel",
            release_on: &[
                ReleaseTrigger::ExplicitClose,
                ReleaseTrigger::ScopeExit,
                ReleaseTrigger::Fault,
                ReleaseTrigger::Cancel,
            ],
            transfer: Transfer::Reject,
        }],
        host_operations: &[
            HostOperation {
                id: "open channel",
                parameters: &[("using", "TestGrant")],
                result: "Outcome of TestChannel because TestIssue",
                effects: &["State"],
                grant_uses: &[GrantUse {
                    parameter: 0,
                    nominal_kind: "TestGrant",
                }],
                resource_uses: &[],
                commit_evidence: None,
                settlement_evidence: "TestSettlement",
                cancellation_contract: CANCELLATION,
            },
            HostOperation {
                id: "send",
                parameters: &[("value", "Int"), ("to", "TestChannel")],
                result: "Outcome of Unit because TestIssue",
                effects: &["State"],
                grant_uses: &[],
                resource_uses: &[ResourceUse {
                    parameter: 1,
                    nominal_kind: "TestChannel",
                    usage: ResourceUsage::BorrowForCall,
                }],
                commit_evidence: Some("TestCommit"),
                settlement_evidence: "TestSettlement",
                cancellation_contract: CANCELLATION,
            },
            HostOperation {
                id: "close channel",
                parameters: &[("channel", "TestChannel")],
                result: "Outcome of TestSettlement because TestIssue",
                effects: &["State"],
                grant_uses: &[],
                resource_uses: &[ResourceUse {
                    parameter: 0,
                    nominal_kind: "TestChannel",
                    usage: ResourceUsage::Consume,
                }],
                commit_evidence: Some("TestCommit"),
                settlement_evidence: "TestSettlement",
                cancellation_contract: CANCELLATION,
            },
        ],
        contracts: &[Contract {
            digest: CANCELLATION,
            text: "Cancellation is observed before each send; a send that started completes and is recorded.",
        }],
        evidence_schema: "rava.test.evidence/1",
    };
}

/// Core file authority joined to the shared extension-resource table (Design 124).
pub const FILES: HostExtension = HostExtension {
    id: "rava.files",
    version: 1,
    language_profile: "0.0.2",
    grant_kinds: &[
        GrantKind {
            nominal_type: "FileRead",
            host_kind: "file-read",
        },
        GrantKind {
            nominal_type: "FileWrite",
            host_kind: "file-write",
        },
    ],
    resource_kinds: &[ResourceKind {
        nominal_type: "Rava.Files.TemporaryDirectory",
        owner: "Rava.Files",
        affinity: Affinity::TaskLocalExclusive,
        close_operation: "finish temporary directory",
        release_on: &[
            ReleaseTrigger::ExplicitClose,
            ReleaseTrigger::ScopeExit,
            ReleaseTrigger::Fault,
            ReleaseTrigger::Cancel,
        ],
        transfer: Transfer::Reject,
    }],
    host_operations: &[
        HostOperation {
            id: "make temporary directory",
            parameters: &[("inside", "RelativePath"), ("using", "FileWrite")],
            result: "Outcome<Rava.Files.TemporaryDirectory,Rava.Files.FilesIssue>",
            effects: &["FileWrite"],
            grant_uses: &[GrantUse {
                parameter: 1,
                nominal_kind: "FileWrite",
            }],
            resource_uses: &[],
            commit_evidence: Some("Rava.Files.ChangeReceipt"),
            settlement_evidence: "Rava.Files.FilesIssue",
            cancellation_contract: "48c40885719dcd0d503400b1108940876de28eda69adb9ad5f65e6bb2d6eb019",
        },
        HostOperation {
            id: "temporary path",
            parameters: &[("of", "Rava.Files.TemporaryDirectory")],
            result: "RelativePath",
            effects: &[],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Files.TemporaryDirectory",
                usage: ResourceUsage::BorrowForCall,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Files.FilesIssue",
            cancellation_contract: "48c40885719dcd0d503400b1108940876de28eda69adb9ad5f65e6bb2d6eb019",
        },
        HostOperation {
            id: "finish temporary directory",
            parameters: &[
                ("directory", "Rava.Files.TemporaryDirectory"),
                ("using", "FileWrite"),
            ],
            result: "Outcome<Rava.Files.ChangeReceipt,Rava.Files.FilesIssue>",
            effects: &["FileWrite"],
            grant_uses: &[GrantUse {
                parameter: 1,
                nominal_kind: "FileWrite",
            }],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Files.TemporaryDirectory",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: Some("Rava.Files.ChangeReceipt"),
            settlement_evidence: "Rava.Files.FilesIssue",
            cancellation_contract: "48c40885719dcd0d503400b1108940876de28eda69adb9ad5f65e6bb2d6eb019",
        },
    ],
    contracts: &[Contract {
        digest: "48c40885719dcd0d503400b1108940876de28eda69adb9ad5f65e6bb2d6eb019",
        text: "Temporary owners capture one directory identity. Path borrows with grant validation; finish consumes even after revocation and performs one bounded captured cleanup. Scope, fault and cancellation release attempt that same cleanup once.",
    }],
    evidence_schema: "rava.files.evidence/1",
};

/// Core Console authority uses the existing shared IO resource kinds.
pub const CONSOLE: HostExtension = HostExtension {
    id: "rava.console",
    version: 1,
    language_profile: "0.0.2",
    grant_kinds: &[GrantKind {
        nominal_type: "Console",
        host_kind: "console",
    }],
    resource_kinds: &[],
    host_operations: &[],
    contracts: &[],
    evidence_schema: "rava.console.evidence/1",
};

/// `Rava.HttpClient`: the HTTP client grant. Response and upload bodies use the
/// shared IO Reader and Writer kinds.
pub const HTTP_CLIENT: HostExtension = HostExtension {
    id: "rava.httpclient",
    version: 1,
    language_profile: "0.0.2",
    grant_kinds: &[GrantKind {
        nominal_type: "Rava.HttpClient.HttpGrant",
        host_kind: "http-client",
    }],
    resource_kinds: &[],
    host_operations: &[],
    contracts: &[],
    evidence_schema: "rava.httpclient.evidence/1",
};

/// `Rava.HttpServer`: the selected listener and task-local reply authority.
pub const HTTP_SERVER: HostExtension = HostExtension {
    id: "rava.httpserver",
    version: 1,
    language_profile: "0.0.2",
    grant_kinds: &[GrantKind {
        nominal_type: "Rava.HttpServer.HttpListener",
        host_kind: "http-server",
    }],
    resource_kinds: &[ResourceKind {
        nominal_type: "Rava.HttpServer.Reply",
        owner: "Rava.HttpServer",
        affinity: Affinity::TaskLocalExclusive,
        close_operation: "discard reply",
        release_on: &[
            ReleaseTrigger::ExplicitClose,
            ReleaseTrigger::ScopeExit,
            ReleaseTrigger::Fault,
            ReleaseTrigger::Cancel,
        ],
        transfer: Transfer::Reject,
    }],
    host_operations: &[
        HostOperation {
            id: "accept request",
            parameters: &[
                ("on", "Rava.HttpServer.HttpListener"),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Rava.HttpServer.Acceptance,Rava.HttpServer.ServerIssue>",
            effects: &["Network"],
            grant_uses: &[GrantUse {
                parameter: 0,
                nominal_kind: "Rava.HttpServer.HttpListener",
            }],
            resource_uses: &[],
            commit_evidence: None,
            settlement_evidence: "Rava.HttpServer.ServeReport",
            cancellation_contract: "97806bb2ad8bde69526a0cb7673508bac421b357435c264412870d79856576b9",
        },
        HostOperation {
            id: "respond",
            parameters: &[
                ("to", "Rava.HttpServer.Reply"),
                ("with", "Rava.HttpServer.Response"),
            ],
            result: "Outcome<Unit,Rava.HttpServer.ServerIssue>",
            effects: &["Network"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.HttpServer.Reply",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.HttpServer.ServeReport",
            cancellation_contract: "97806bb2ad8bde69526a0cb7673508bac421b357435c264412870d79856576b9",
        },
        HostOperation {
            id: "discard reply",
            parameters: &[("reply", "Rava.HttpServer.Reply")],
            result: "Outcome<Unit,Rava.HttpServer.ServerIssue>",
            effects: &["Network"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.HttpServer.Reply",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.HttpServer.ServeReport",
            cancellation_contract: "97806bb2ad8bde69526a0cb7673508bac421b357435c264412870d79856576b9",
        },
        HostOperation {
            id: "stop serving",
            parameters: &[("on", "Rava.HttpServer.HttpListener")],
            result: "Outcome<Unit,Rava.HttpServer.ServerIssue>",
            effects: &["Network"],
            grant_uses: &[GrantUse {
                parameter: 0,
                nominal_kind: "Rava.HttpServer.HttpListener",
            }],
            resource_uses: &[],
            commit_evidence: None,
            settlement_evidence: "Rava.HttpServer.ServeReport",
            cancellation_contract: "97806bb2ad8bde69526a0cb7673508bac421b357435c264412870d79856576b9",
        },
    ],
    contracts: &[Contract {
        digest: "97806bb2ad8bde69526a0cb7673508bac421b357435c264412870d79856576b9",
        text: "Replies are task-local single-use authority. Respond and discard consume ownership even after cancellation. Scope exit, revocation and handler failure settle each accepted request once; admission stops before bounded draining. Response validation precedes commitment.",
    }],
    evidence_schema: "rava.httpserver.evidence/1",
};

/// `Rava.Database`: the database grant and the task-local leases and cursors it acquires.
/// Every operation consumes its lease or cursor and publishes a fresh one on success.
pub const DATABASE: HostExtension = HostExtension {
    id: "rava.database",
    version: 1,
    language_profile: "0.0.2",
    grant_kinds: &[GrantKind {
        nominal_type: "Rava.Database.DatabaseGrant",
        host_kind: "database",
    }],
    resource_kinds: &[
        ResourceKind {
            nominal_type: "Rava.Database.Lease",
            owner: "Rava.Database",
            affinity: Affinity::TaskLocalExclusive,
            close_operation: "close database",
            release_on: &[
                ReleaseTrigger::ExplicitClose,
                ReleaseTrigger::ScopeExit,
                ReleaseTrigger::Fault,
                ReleaseTrigger::Cancel,
            ],
            transfer: Transfer::Reject,
        },
        ResourceKind {
            nominal_type: "Rava.Database.Cursor",
            owner: "Rava.Database",
            affinity: Affinity::TaskLocalExclusive,
            close_operation: "abandon rows",
            release_on: &[
                ReleaseTrigger::ExplicitClose,
                ReleaseTrigger::ScopeExit,
                ReleaseTrigger::Fault,
                ReleaseTrigger::Cancel,
            ],
            transfer: Transfer::Reject,
        },
    ],
    host_operations: &[
        HostOperation {
            id: "lease database",
            parameters: &[
                ("using", "Rava.Database.DatabaseGrant"),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Rava.Database.Lease,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
            effects: &["FileRead", "FileWrite", "Network", "State"],
            grant_uses: &[GrantUse {
                parameter: 0,
                nominal_kind: "Rava.Database.DatabaseGrant",
            }],
            resource_uses: &[],
            commit_evidence: None,
            settlement_evidence: "Rava.Database.CloseReceipt",
            cancellation_contract: database_contracts::OPERATION,
        },
        HostOperation {
            id: "execute statement",
            parameters: &[
                ("value", "Rava.Database.Statement"),
                ("in", "Rava.Database.Lease"),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Rava.Database.Executed,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
            effects: &["FileRead", "FileWrite", "Network", "State"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 1,
                nominal_kind: "Rava.Database.Lease",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: Some("Rava.Database.CommandReceipt"),
            settlement_evidence: "Rava.Database.CloseReceipt",
            cancellation_contract: database_contracts::OPERATION,
        },
        HostOperation {
            id: "query rows",
            parameters: &[
                ("for", "Rava.Database.Statement"),
                ("in", "Rava.Database.Lease"),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Rava.Database.Cursor,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
            effects: &["FileRead", "FileWrite", "Network", "State"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 1,
                nominal_kind: "Rava.Database.Lease",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Database.CloseReceipt",
            cancellation_contract: database_contracts::OPERATION,
        },
        HostOperation {
            id: "next row",
            parameters: &[("in", "Rava.Database.Cursor"), ("wait", "Rava.IO.Wait")],
            result: "Outcome<Rava.Database.RowStep,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
            effects: &["FileRead", "FileWrite", "Network", "State"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Database.Cursor",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Database.CloseReceipt",
            cancellation_contract: database_contracts::OPERATION,
        },
        HostOperation {
            id: "finish rows",
            parameters: &[("in", "Rava.Database.Cursor"), ("wait", "Rava.IO.Wait")],
            result: "Outcome<Rava.Database.FinishedRows,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
            effects: &["FileRead", "FileWrite", "Network", "State"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Database.Cursor",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: Some("Rava.Database.CommandReceipt"),
            settlement_evidence: "Rava.Database.CloseReceipt",
            cancellation_contract: database_contracts::OPERATION,
        },
        HostOperation {
            id: "abandon rows",
            parameters: &[("in", "Rava.Database.Cursor")],
            result: "Outcome<Rava.Database.CloseReceipt,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
            effects: &["FileRead", "FileWrite", "Network", "State"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Database.Cursor",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Database.CloseReceipt",
            cancellation_contract: database_contracts::CLOSE,
        },
        HostOperation {
            id: "begin transaction",
            parameters: &[
                ("in", "Rava.Database.Lease"),
                ("options", "Rava.Database.TransactionOptions"),
                ("wait", "Rava.IO.Wait"),
            ],
            result: "Outcome<Rava.Database.Lease,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
            effects: &["FileRead", "FileWrite", "Network", "State"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Database.Lease",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Database.CloseReceipt",
            cancellation_contract: database_contracts::OPERATION,
        },
        HostOperation {
            id: "commit transaction",
            parameters: &[("in", "Rava.Database.Lease"), ("wait", "Rava.IO.Wait")],
            result: "Outcome<Rava.Database.Executed,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
            effects: &["FileRead", "FileWrite", "Network", "State"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Database.Lease",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: Some("Rava.Database.CommandReceipt"),
            settlement_evidence: "Rava.Database.CloseReceipt",
            cancellation_contract: database_contracts::OPERATION,
        },
        HostOperation {
            id: "rollback transaction",
            parameters: &[("in", "Rava.Database.Lease"), ("wait", "Rava.IO.Wait")],
            result: "Outcome<Rava.Database.Executed,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
            effects: &["FileRead", "FileWrite", "Network", "State"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Database.Lease",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: Some("Rava.Database.CommandReceipt"),
            settlement_evidence: "Rava.Database.CloseReceipt",
            cancellation_contract: database_contracts::OPERATION,
        },
        HostOperation {
            id: "release database",
            parameters: &[("in", "Rava.Database.Lease"), ("wait", "Rava.IO.Wait")],
            result: "Outcome<Rava.Database.CloseReceipt,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
            effects: &["FileRead", "FileWrite", "Network", "State"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Database.Lease",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Database.CloseReceipt",
            cancellation_contract: database_contracts::OPERATION,
        },
        HostOperation {
            id: "close database",
            parameters: &[("in", "Rava.Database.Lease")],
            result: "Outcome<Rava.Database.CloseReceipt,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>",
            effects: &["FileRead", "FileWrite", "Network", "State"],
            grant_uses: &[],
            resource_uses: &[ResourceUse {
                parameter: 0,
                nominal_kind: "Rava.Database.Lease",
                usage: ResourceUsage::Consume,
            }],
            commit_evidence: None,
            settlement_evidence: "Rava.Database.CloseReceipt",
            cancellation_contract: database_contracts::CLOSE,
        },
    ],
    contracts: &[
        Contract {
            digest: database_contracts::OPERATION,
            text: "Cancellation or expiry stops new driver work and interrupts a running step; a receipt already recorded wins, otherwise the reason keeps the best observed commitment, and the consumed owner is settled before the call returns.",
        },
        Contract {
            digest: database_contracts::CLOSE,
            text: "Closing and abandoning are admitted during cancellation and revocation; they roll back an open transaction when they can, never commit, and release the session once.",
        },
    ],
    evidence_schema: "rava.database.evidence/1",
};

#[cfg(test)]
mod tests {
    use super::{test_extension::EXTENSION, *};

    const EFFECTS: &[&str] = &[
        "FileRead",
        "FileWrite",
        "Network",
        "Clock",
        "Random",
        "Console",
        "State",
        "Task",
    ];

    #[test]
    fn the_test_extension_registers_and_release_builds_register_only_their_domains() {
        assert_eq!(validate(&[EXTENSION], EFFECTS), Ok(()));
        let profile_0_2 = [EFFECTS, &["Environment", "Secret"]].concat();
        assert_eq!(validate(registered(), &profile_0_2), Ok(()));
        assert_eq!(
            registered()
                .iter()
                .map(|extension| (extension.id, extension.language_profile))
                .collect::<Vec<_>>(),
            [
                ("rava.io", "0.0.2"),
                ("rava.work", "0.0.2"),
                ("rava.security", "0.0.2"),
                ("rava.files", "0.0.2"),
                ("rava.console", "0.0.2"),
                ("rava.httpclient", "0.0.2"),
                ("rava.httpserver", "0.0.2"),
                ("rava.database", "0.0.2")
            ]
        );
        // Ports is affine and closes through the consuming `close ports`.
        assert!(affine("Rava.Work.Ports"));
        assert!(!affine("Stream") && !affine("Ports"));
        assert_eq!(
            operation("Rava.Work", "send item").map(|op| op.resource_uses[0].usage),
            Some(ResourceUsage::BorrowForCall)
        );
        assert_eq!(
            operation("Rava.Work", "close ports").map(|op| op.resource_uses[0].usage),
            Some(ResourceUsage::Consume)
        );
        assert!(operation("Rava.IO", "send item").is_none());
        // Every contract digest is the SHA-256 of its text.
        use sha2::Digest as _;
        for extension in registered() {
            for contract in extension.contracts {
                let digest = sha2::Sha256::digest(contract.text.as_bytes());
                let hex = digest
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>();
                assert_eq!(hex, contract.digest, "{}", contract.text);
            }
        }
        assert!(grant_kind("TestGrant").is_none());
        assert_eq!(
            grant_kind("Rava.Environment.EnvironmentGrant").map(|kind| kind.host_kind),
            Some("environment")
        );
    }

    fn refused(extension: HostExtension, effects: &[&str], phrase: &str) {
        let error = validate(&[extension], effects).unwrap_err();
        assert!(error.0.contains(phrase), "{}", error.0);
    }

    #[test]
    fn unknown_roles_effects_and_contracts_are_refused() {
        // N19: an effect outside the language profile.
        refused(EXTENSION, &["Clock"], "does not have");
        // A repeated extension id or kind.
        let error = validate(&[EXTENSION, EXTENSION], EFFECTS).unwrap_err();
        assert!(error.0.contains("repeated"), "{}", error.0);
        // An operation that names a grant kind its extension does not define.
        let foreign = HostOperation {
            grant_uses: &[GrantUse {
                parameter: 0,
                nominal_kind: "FileRead",
            }],
            ..EXTENSION.host_operations[0]
        };
        let operations = [
            foreign,
            EXTENSION.host_operations[1],
            EXTENSION.host_operations[2],
        ];
        let leaked: &'static [HostOperation] = Box::leak(Box::new(operations));
        refused(
            HostExtension {
                host_operations: leaked,
                ..EXTENSION
            },
            EFFECTS,
            "does not define",
        );
        // A cancellation contract that is absent.
        refused(
            HostExtension {
                contracts: &[],
                ..EXTENSION
            },
            EFFECTS,
            "does not carry",
        );
    }

    #[test]
    fn resource_kinds_close_through_a_consuming_operation_and_keep_their_affinity() {
        let wrong_close = ResourceKind {
            close_operation: "send",
            ..EXTENSION.resource_kinds[0]
        };
        refused(
            HostExtension {
                resource_kinds: Box::leak(Box::new([wrong_close])),
                ..EXTENSION
            },
            EFFECTS,
            "consuming it",
        );
        let shared = ResourceKind {
            transfer: Transfer::CheckedImmutableShare,
            ..EXTENSION.resource_kinds[0]
        };
        refused(
            HostExtension {
                resource_kinds: Box::leak(Box::new([shared])),
                ..EXTENSION
            },
            EFFECTS,
            "cannot be shared",
        );
        let silent = ResourceKind {
            release_on: &[],
            ..EXTENSION.resource_kinds[0]
        };
        refused(
            HostExtension {
                resource_kinds: Box::leak(Box::new([silent])),
                ..EXTENSION
            },
            EFFECTS,
            "no release trigger",
        );
    }
}
