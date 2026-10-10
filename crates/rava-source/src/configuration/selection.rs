//! Selection copies one approved row into immutable Design 65 Configuration.
use super::{admission::*, catalog::hash, parser, *};
use crate::package_identity::{Digest, document::Document};
use std::{mem::size_of, sync::Arc};
#[derive(Clone, Copy, Debug)]
pub struct ConfigurationSelection<'a> {
    pub root_configuration: Option<&'a str>,
    pub root_features: &'a [&'a str],
    pub target: &'a str,
    pub profile: BuildProfile,
}
#[derive(Debug)]
pub struct CheckedConfiguration {
    record: Configuration,
    canonical: Vec<u8>,
    digest: Digest,
    catalog: Arc<CheckedToolchainCatalog>,
    metadata_bytes: usize,
}
impl CheckedToolchainCatalog {
    /// Restore exact canonical bytes through this catalog's host-approved row.
    /// The caller admits its borrowed bytes/catalog before passing the remaining
    /// allowance for this parser index and the selected Configuration's storage.
    pub fn select_canonical(
        self: &Arc<Self>,
        bytes: &[u8],
        expected: &Digest,
        remaining_graph_metadata: usize,
    ) -> Result<CheckedConfiguration, ConfigurationError> {
        bound("configuration bytes", MAX_CONFIGURATION_BYTES, bytes.len())?;
        super::catalog::check_hash(bytes, expected).map_err(|mut error| {
            error.kind = ConfigurationErrorKind::Identity;
            error.field = "configuration digest";
            error
        })?;
        let maximum = remaining_graph_metadata.min(MAX_CONFIGURATION_BYTES);
        let mut ledger = Ledger::new("configuration restoration bytes", maximum, maximum);
        ledger.reserve(size_of::<[&str; 6]>() + size_of::<ConfigurationSelection<'_>>())?;
        let document = Document::parse_with_depth_limit(bytes, &mut ledger, 64);
        let document = ledger.input(document, "configuration")?;
        let root = document.root();
        ledger.input(
            root.fields(&[
                "engines",
                "expected_standard_bundle_digest",
                "host_build_profile",
                "language_profile",
                "profile",
                "root_configuration",
                "root_features",
                "schema",
                "target",
                "toolchain",
                "version",
            ]),
            "configuration fields",
        )?;
        let field = |name| {
            root.field(name)
                .map_err(|error| fail(ConfigurationErrorKind::Shape, name, error.0))
        };
        require(
            ledger.input(field("schema")?.ascii(), "schema")? == "rava.build-configuration"
                && ledger.input(field("version")?.number(), "version")? == 1,
            "configuration schema",
            "unsupported Configuration schema or version",
        )?;
        let profile = match ledger.input(field("profile")?.ascii(), "profile")? {
            "development" => BuildProfile::Development,
            "release" => BuildProfile::Release,
            _ => {
                return Err(fail(
                    ConfigurationErrorKind::Unsupported,
                    "profile",
                    "unsupported build profile",
                ));
            }
        };
        let name = field("root_configuration")?;
        let root_configuration = if name.null() {
            None
        } else {
            Some(ledger.input(name.ascii(), "root_configuration")?)
        };
        let target = ledger.input(field("target")?.ascii(), "target")?;
        let features = field("root_features")?;
        let values = ledger.input(features.array(), "root_features")?;
        bound("root features", 6, features.count())?;
        let mut root_features = [""; 6];
        for (index, value) in values.enumerate() {
            root_features[index] = ledger.input(value.ascii(), "root_features")?;
        }
        let selected = self.select(
            ConfigurationSelection {
                root_configuration,
                root_features: &root_features[..features.count()],
                target,
                profile,
            },
            maximum - ledger.used(),
        )?;
        if selected.canonical_bytes() != bytes || selected.digest() != expected {
            return Err(fail(
                ConfigurationErrorKind::Identity,
                "configuration",
                "retained Configuration differs from its selected approved catalog row",
            ));
        }
        Ok(selected)
    }

    pub fn select(
        self: &Arc<Self>,
        input: ConfigurationSelection<'_>,
        remaining_graph_metadata: usize,
    ) -> Result<CheckedConfiguration, ConfigurationError> {
        self.select_with(input, None, remaining_graph_metadata)
    }

    /// Select a configuration that composes native code (Design 110): the
    /// approved row's toolchain with the host's four native tools and Rust
    /// toolchain. The host's `cc` must be the row's `cc`.
    pub fn select_native(
        self: &Arc<Self>,
        input: ConfigurationSelection<'_>,
        composition: &NativeComposition,
        remaining_graph_metadata: usize,
    ) -> Result<CheckedConfiguration, ConfigurationError> {
        self.select_with(input, Some(composition), remaining_graph_metadata)
    }

    fn select_with(
        self: &Arc<Self>,
        input: ConfigurationSelection<'_>,
        composition: Option<&NativeComposition>,
        remaining_graph_metadata: usize,
    ) -> Result<CheckedConfiguration, ConfigurationError> {
        require(
            parser::valid_target(input.target),
            "target",
            "unsupported configured target",
        )?;
        bound("root features", 6, input.root_features.len())?;
        require(
            input.root_configuration.is_none_or(parser::valid_name),
            "root_configuration",
            "expected a lowercase configuration name",
        )?;
        require(
            input.root_features.iter().all(|f| parser::valid_name(f))
                && input.root_features.windows(2).all(|p| p[0] < p[1]),
            "root_features",
            "root features are distinct lowercase names in canonical order",
        )?;
        require(
            input.root_configuration.is_some() || input.root_features.is_empty(),
            "root_features",
            "features belong to an explicitly selected root configuration",
        )?;
        let index = self
            .record
            .rows
            .iter()
            .position(|r| r.target == input.target && r.profile == input.profile)
            .ok_or_else(|| {
                fail(
                    ConfigurationErrorKind::Unsupported,
                    "target/profile",
                    "the expected catalog has no selected row",
                )
            })?;
        if !self.approved[index] {
            return Err(fail(
                ConfigurationErrorKind::Approval,
                "target/profile",
                "the host has not approved the selected catalog row",
            ));
        }
        let row = &self.record.rows[index];
        let mut ledger = Ledger::new(
            "configuration metadata bytes",
            remaining_graph_metadata,
            MAX_CONFIGURATION_BYTES,
        );
        ledger.reserve(size_of::<CheckedConfiguration>())?;
        let encoded = ledger.encode(&row.toolchain)?;
        let document = Document::parse_with_depth_limit(&encoded, &mut ledger, 64);
        let document = ledger.input(document, "toolchain")?;
        let charge = document.charge();
        let toolchain = parser::Parser {
            ledger: &mut ledger,
            file_count: &mut 0,
        }
        .toolchain(document.root())?;
        drop(document);
        ledger.release(charge);
        let encoded_charge = encoded.capacity();
        drop(encoded);
        ledger.release(encoded_charge);
        let toolchain = match composition {
            None => toolchain,
            Some(composition) => composition.apply(toolchain, &mut ledger)?,
        };
        let mut root_features = ledger.vector(input.root_features.len())?;
        for feature in input.root_features {
            root_features.push(ledger.copy(feature)?);
        }
        let root_configuration = input
            .root_configuration
            .map(|name| ledger.copy(name))
            .transpose()?;
        let standard = ledger.copy(self.record.expected_standard_bundle_digest.as_str())?;
        let expected_standard_bundle_digest = Digest::try_from(standard)
            .map_err(|e| fail(ConfigurationErrorKind::Identity, "standard", e.0))?;
        let record = Configuration {
            root_configuration,
            root_features,
            target: ledger.copy(input.target)?,
            profile: input.profile,
            language_profile: ledger.copy(&self.record.language_profile)?,
            toolchain,
            expected_standard_bundle_digest,
        };
        let canonical = ledger.encode(&record)?;
        let digest = hash(&canonical, &mut ledger)?;
        Ok(CheckedConfiguration {
            record,
            canonical,
            digest,
            catalog: Arc::clone(self),
            metadata_bytes: ledger.used(),
        })
    }
}
/// The host's native composition tools (Design 110, decision 1): inventory
/// digests for `ar`, `cc`, `cxx` and `ranlib`, and the Rust toolchain.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeComposition {
    pub tools: [(String, Digest); 4],
    pub rust_toolchain: Digest,
    /// The adapter SDK source closure (Design 111, decision 3).
    pub native_sdk: Digest,
}
impl NativeComposition {
    pub fn new(
        tools: [(String, Digest); 4],
        rust_toolchain: Digest,
        native_sdk: Digest,
    ) -> Result<Self, ConfigurationError> {
        let keys: Vec<&str> = tools.iter().map(|(key, _)| key.as_str()).collect();
        require(
            keys == ["ar", "cc", "cxx", "ranlib"],
            "native_tools",
            "native composition names exactly ar, cc, cxx and ranlib",
        )?;
        Ok(Self {
            tools,
            rust_toolchain,
            native_sdk,
        })
    }
    fn apply(
        &self,
        mut toolchain: Toolchain,
        ledger: &mut Ledger,
    ) -> Result<Toolchain, ConfigurationError> {
        let row_cc = toolchain
            .native_tools
            .iter()
            .find(|tool| tool.key == "cc")
            .map(|tool| tool.digest.clone());
        let host_cc = &self.tools[1].1;
        require(
            row_cc.as_ref() == Some(host_cc),
            "native_tools",
            "the host's cc differs from the approved catalog row's cc",
        )?;
        let mut native_tools = ledger.vector(4)?;
        for (key, digest) in &self.tools {
            native_tools.push(NativeToolIdentity {
                key: ledger.copy(key)?,
                digest: digest.clone(),
            });
        }
        toolchain.native_tools = native_tools;
        toolchain.rust_toolchain = Some(self.rust_toolchain.clone());
        toolchain.native_sdk = Some(self.native_sdk.clone());
        Ok(toolchain)
    }
}

impl CheckedConfiguration {
    /// Whether this configuration composes native code.
    pub fn is_native(&self) -> bool {
        self.record.toolchain.rust_toolchain.is_some()
    }
    pub fn record(&self) -> &Configuration {
        &self.record
    }
    pub fn canonical_bytes(&self) -> &[u8] {
        &self.canonical
    }
    pub fn digest(&self) -> &Digest {
        &self.digest
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn catalog(&self) -> &Arc<CheckedToolchainCatalog> {
        &self.catalog
    }
}
