//! Linker attestations for direct calls in verified bundled source snapshots.
//!
//! These entries are built by package resolution, never by parsing a source name.
use rava_core::{CollectionOp, resources::Operation};
use rava_source::Span;
use rava_source::identity::SymbolKey;
use std::collections::BTreeMap;

/// Linker-owned attestations, including types in modules with no kernel calls.
#[derive(Clone, Debug, Default)]
pub(crate) struct Calls {
    /// The language profile this compilation checks against (Design 112).
    pub profile: rava_core::LanguageProfile,
    /// Whether the compiled modules may call the I/O test registration's
    /// operations (Design 112, increment 5).
    pub test_registration: bool,
    pub linked_symbols: Option<std::sync::Arc<crate::package::local::LinkedSymbols>>,
    pub presentation: Option<std::sync::Arc<crate::elaboration::presentation::NamePresentation>>,
    pub entries: Vec<(Span, StandardIntrinsic)>,
    /// Call sites of native adapter bridge bindings, attested by package
    /// resolution in each bridge's owner module (Design 61 section 3).
    pub adapter_calls: Vec<(Span, AdapterBridge)>,
    /// Every reserved bridge, with its types resolved in its owner module,
    /// in adapter-table order.
    pub adapter_bridges: Vec<AdapterBridge>,
    pub declarations: BTreeMap<String, DeclarationOrigin>,
    pub symbols: BTreeMap<(rava_source::identity::SymbolKind, String), DeclarationOrigin>,
    pub initializer_origins: BTreeMap<String, DeclarationOrigin>,
    pub entry_origins: BTreeMap<String, DeclarationOrigin>,
    pub source_ownership: Option<
        Result<
            std::sync::Arc<rava_core::source_ownership::SourceOwnershipTable>,
            rava_source::Diagnostic,
        >,
    >,
}
impl Calls {
    pub(crate) fn http_serving_intrinsic(&self, spelling: &str) -> Option<StandardIntrinsic> {
        use rava_source::identity::{ModuleIdentity, SymbolKind};
        let origin = self
            .symbols
            .get(&(SymbolKind::Function, spelling.to_owned()))?;
        if !matches!(&origin.key.module, ModuleIdentity::Standard {bundle_digest,domain} if bundle_digest == rava_stdlib::BUNDLE_DIGEST && domain == "Rava.HttpServer")
            || origin.key.name != ["serve"]
        {
            return None;
        }
        self.entries
            .iter()
            .find(|(_, op)| {
                op.domain == "Rava.HttpServer" && op.operation == CollectionOp::HttpServe
            })
            .map(|(_, op)| op.clone())
    }
    pub(crate) fn is_json_pointer_function(&self, spelling: &str) -> bool {
        use rava_source::identity::{ModuleIdentity, SymbolKind};
        self.symbols
            .get(&(SymbolKind::Function, spelling.to_owned()))
            .is_some_and(|origin| match (&origin.key.module, &origin.key.name[..]) {
                (
                    ModuleIdentity::Standard {
                        bundle_digest,
                        domain,
                    },
                    [name],
                ) => {
                    bundle_digest == rava_stdlib::BUNDLE_DIGEST
                        && domain == "Rava.Json"
                        && matches!(
                            name.as_str(),
                            "node at" | "string at" | "number at" | "integer at" | "boolean at"
                        )
                }
                _ => false,
            })
    }

    pub(crate) fn source_ownership(
        &self,
    ) -> Result<Option<&rava_core::source_ownership::SourceOwnershipTable>, rava_source::Diagnostic>
    {
        self.source_ownership
            .as_ref()
            .map(|table| {
                table
                    .as_ref()
                    .map(std::sync::Arc::as_ref)
                    .map_err(Clone::clone)
            })
            .transpose()
    }
}
#[derive(Clone, Debug)]
pub(crate) struct DeclarationOrigin {
    pub key: SymbolKey,
    pub public: bool,
}
impl std::ops::Deref for Calls {
    type Target = Vec<(Span, StandardIntrinsic)>;
    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}
impl std::ops::DerefMut for Calls {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.entries
    }
}

pub(crate) const ARGUMENTS_KERNEL: &str = "$KernelArguments";

impl Calls {
    /// Whether `spelling` names a registered task-local exclusive resource kind
    /// of a bundled module, such as `Rava.Work.Ports`, by its declaration's
    /// standard nominal identity (Design 112, increment 4). Such types are
    /// affine and never cross a task boundary.
    pub(crate) fn registered_affine(&self, spelling: &str) -> bool {
        self.declarations.get(spelling).is_some_and(|origin| {
            match (&origin.key.module, &origin.key.name[..]) {
                (
                    rava_source::identity::ModuleIdentity::Standard {
                        bundle_digest,
                        domain,
                    },
                    [name],
                ) => {
                    bundle_digest == rava_stdlib::BUNDLE_DIGEST
                        && rava_source::extensions::affine(&format!("{domain}.{name}"))
                }
                _ => false,
            }
        })
    }
}

/// Each bundled carrier's kernel and the private type name it takes in
/// checked source: `$` and the kernel's builtin name (Design 112).
pub(crate) const KERNEL_BINDINGS: &[(&str, &str)] = &[
    ("KernelArguments", ARGUMENTS_KERNEL),
    ("KernelPattern", "$KernelPattern"),
    ("KernelReplacement", "$KernelReplacement"),
    ("KernelUrl", "$KernelUrl"),
    ("KernelHeaderName", "$KernelHeaderName"),
    ("KernelHeaderValue", "$KernelHeaderValue"),
    ("KernelCookie", "$KernelCookie"),
    ("KernelGenerator", "$KernelGenerator"),
    ("KernelEnvironmentGrant", "$KernelEnvironmentGrant"),
    ("KernelDeadline", "$KernelDeadline"),
    ("KernelAuthenticator", "$KernelAuthenticator"),
    ("KernelDigest", "$KernelDigest"),
    ("KernelIdentifier", "$KernelIdentifier"),
    ("KernelPasswordRecord", "$KernelPasswordRecord"),
    ("KernelSealedBytes", "$KernelSealedBytes"),
    ("KernelSignature", "$KernelSignature"),
    ("KernelVerificationKey", "$KernelVerificationKey"),
    ("KernelEntropyGrant", "$KernelEntropyGrant"),
    ("KernelSecretGrant", "$KernelSecretGrant"),
    ("KernelSecretExportGrant", "$KernelSecretExportGrant"),
    ("KernelHttpGrant", "$KernelHttpGrant"),
    ("KernelHttpListener", "$KernelHttpListener"),
    ("KernelDatabaseGrant", "$KernelDatabaseGrant"),
];
/// The private type name of `carrier`'s kernel.
pub(crate) fn kernel_binding(carrier: &rava_core::standard::Carrier) -> &'static str {
    KERNEL_BINDINGS
        .iter()
        .find(|(kernel, _)| *kernel == carrier.kernel)
        .map(|(_, binding)| *binding)
        .expect("every carrier has a kernel binding")
}
/// The bundled carrier whose kernel's private type name is `name`.
pub(crate) fn carrier_of(name: &str) -> Option<&'static rava_core::standard::Carrier> {
    let (kernel, _) = KERNEL_BINDINGS
        .iter()
        .find(|(_, binding)| *binding == name)?;
    rava_core::standard::CARRIERS
        .iter()
        .find(|carrier| carrier.kernel == *kernel)
}
/// The bundled carrier whose public type is `name`, `<domain>.<alias>`.
pub(crate) fn carrier_public(name: &str) -> Option<&'static rava_core::standard::Carrier> {
    rava_core::standard::CARRIERS.iter().find(|carrier| {
        name.strip_prefix(carrier.domain)
            .and_then(|rest| rest.strip_prefix('.'))
            == Some(carrier.alias)
    })
}

/// One native adapter operation's bridge binding (Design 61 sections 2 and
/// 3). Package resolution introduces it only from a checked declaration, only
/// in the declaration's owner module.
#[derive(Clone, Debug)]
pub(crate) struct AdapterBridge {
    /// Index in the adapter table: descriptors sorted by owner and adapter key.
    pub adapter: u32,
    /// Index in the adapter's operations, sorted by operation key.
    pub operation: u32,
    /// The owner module, where the binding exists.
    pub owner: rava_source::identity::ModuleIdentity,
    /// The declaration file in the owner's package.
    pub path: String,
    pub adapter_key: String,
    pub key: String,
    pub binding: String,
    /// Labels and source types, resolved in the owner module.
    pub parameters: Vec<(String, rava_syntax::Type)>,
    pub result: rava_syntax::Type,
    pub callback_policy: rava_source::native::CallbackPolicy,
    /// The bridge_binding string in the declaration's original JSON.
    pub origin: Span,
}

#[derive(Clone, Debug)]
pub(crate) struct StandardIntrinsic {
    pub operation: CollectionOp,
    pub bundle_digest: String,
    pub source_digest: String,
    pub domain: String,
}

pub(crate) fn operations(domain: &str) -> &'static [Operation] {
    match domain {
        "Rava.String" => rava_core::strings::OPERATIONS,
        "Rava.Summary" => rava_core::summaries::OPERATIONS,
        "Rava.Text" => rava_core::texts::OPERATIONS,
        "Rava.List" => rava_core::lists::OPERATIONS,
        "Rava.Statistics" => rava_core::statistics::OPERATIONS,
        "Rava.Mathematics" => rava_core::mathematics::OPERATIONS,
        "Rava.Arguments" => rava_core::arguments::OPERATIONS,
        "Rava.Pattern" => rava_core::patterns::OPERATIONS,
        "Rava.Time" => rava_core::time::OPERATIONS,
        "Rava.Console" => rava_core::console::OPERATIONS,
        "Rava.Files" => rava_core::files::OPERATIONS,
        "Rava.HttpClient" => rava_core::httpclient::OPERATIONS,
        "Rava.HttpServer" => rava_core::httpserver::OPERATIONS,
        "Rava.Decisions" => rava_core::decisions::OPERATIONS,
        "Rava.Database" => rava_core::database::OPERATIONS,
        "Rava.Toml" => rava_core::toml::OPERATIONS,
        "Rava.Csv" => rava_core::csv::OPERATIONS,
        "Rava.Url" => rava_core::protocols::URL_OPERATIONS,
        "Rava.Http" => rava_core::protocols::HTTP_OPERATIONS,
        "Rava.Binary" => rava_core::binary::OPERATIONS,
        "Rava.Bytes" => rava_core::bytes::OPERATIONS,
        "Rava.Random" => rava_core::random::OPERATIONS,
        "Rava.Environment" => rava_core::environment::OPERATIONS,
        "Rava.IO" => rava_core::io::OPERATIONS,
        "Rava.Work" => rava_core::work::OPERATIONS,
        "Rava.Security" => rava_core::security::OPERATIONS,
        "Rava.Codec" => &rava_core::codec::OPERATIONS[..2],
        "Rava.Json" => &rava_core::codec::OPERATIONS[2..],
        _ => &[],
    }
}
pub(crate) fn lookup_private(domain: &str, name: &str) -> Option<CollectionOp> {
    let prefix = format!(
        "_rava_{}_",
        domain.strip_prefix("Rava.")?.to_ascii_lowercase()
    );
    let suffix = name.strip_prefix(&prefix)?;
    if domain == "Rava.HttpServer" && suffix == "serve" {
        return Some(CollectionOp::HttpServe);
    }
    if domain == "Rava.Work" && suffix == "run_workers" {
        return Some(CollectionOp::RunWorkers);
    }
    if domain == "Rava.List" {
        return match suffix {
            "prepend" => Some(CollectionOp::ListPrepend),
            "reverse" => Some(CollectionOp::ListReverse),
            _ => None,
        };
    }
    operations(domain).iter().find_map(|op| {
        (op.name.replace(' ', "_") == suffix)
            .then(|| CollectionOp::from_code(op.code).ok())
            .flatten()
    })
}
/// The I/O test registration's operation `name` names, `_rava_test_` and
/// the operation's words joined by underscores.
pub(crate) fn lookup_test(name: &str) -> Option<CollectionOp> {
    let suffix = name.strip_prefix("_rava_test_")?;
    rava_core::io::TEST_OPERATIONS.iter().find_map(|op| {
        (op.name.replace(' ', "_") == suffix)
            .then(|| CollectionOp::from_code(op.code).ok())
            .flatten()
    })
}
impl StandardIntrinsic {
    pub(crate) fn descriptor(&self) -> Option<&'static Operation> {
        if self.bundle_digest != rava_stdlib::BUNDLE_DIGEST
            || !rava_source::identity::valid_digest(&self.source_digest)
        {
            return None;
        }
        if self.domain == "Rava.HttpServer" && self.operation == CollectionOp::HttpServe {
            return Some(&rava_core::httpserver::SERVE);
        }
        if self.domain == "Rava.Work" && self.operation == CollectionOp::RunWorkers {
            return Some(&rava_core::work::RUN_WORKERS);
        }
        let tests: &[Operation] = if self.domain == "Rava.IO" {
            rava_core::io::TEST_OPERATIONS
        } else {
            &[]
        };
        operations(&self.domain)
            .iter()
            .chain(tests)
            .find(|op| op.code == self.operation as u32)
    }
    /// Whether this call borrows its `label` argument for the call, as its
    /// registered host operation declares (Design 112, increment 4); every
    /// other affine argument moves.
    pub(crate) fn borrows(&self, label: &str) -> bool {
        let Some(descriptor) = self.descriptor() else {
            return false;
        };
        let Some(operation) = rava_source::extensions::operation(&self.domain, descriptor.name)
        else {
            return false;
        };
        operation.resource_uses.iter().any(|usage| {
            usage.usage == rava_source::extensions::ResourceUsage::BorrowForCall
                && descriptor
                    .parameters
                    .get(usage.parameter as usize)
                    .is_some_and(|(name, _)| *name == label)
        })
    }
}
