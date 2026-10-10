//! Borrowed canonical binding metadata; bodies contribute verified digests.
use super::*;
use records::{Error as EncodeError, Record, Writer};
struct Key<'a>(&'a SymbolKey);
struct Module<'a>(&'a ModuleIdentity);
impl Record for Module<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        match self.0 {
            ModuleIdentity::Project { domain } => {
                w.object(&[("domain", domain), ("origin", &"project")])
            }
            ModuleIdentity::Local { instance, domain } => w.object(&[
                ("domain", domain),
                ("instance", instance),
                ("origin", &"local"),
            ]),
            ModuleIdentity::Published { instance, domain } => w.object(&[
                ("domain", domain),
                ("instance", instance),
                ("origin", &"published"),
            ]),
            ModuleIdentity::Standalone { domain } => {
                w.object(&[("domain", domain), ("origin", &"standalone")])
            }
            ModuleIdentity::Core { catalog_digest } => {
                w.object(&[("catalog_digest", catalog_digest), ("origin", &"core")])
            }
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => w.object(&[
                ("bundle_digest", bundle_digest),
                ("domain", domain),
                ("origin", &"standard"),
            ]),
        }
    }
}
impl Record for Key<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        let kind = match self.0.kind {
            SymbolKind::Function => "function",
            SymbolKind::Record => "record",
            SymbolKind::Variant => "variant",
            SymbolKind::Alias => "alias",
            SymbolKind::Noun => "noun",
            SymbolKind::Members => "members",
            SymbolKind::Rule => "rule",
            SymbolKind::Constant => "constant",
            SymbolKind::Field => "field",
            SymbolKind::Case => "case",
            SymbolKind::Builtin => "builtin",
        };
        w.object(&[
            ("kind", &kind),
            ("module", &Module(&self.0.module)),
            ("name", &self.0.name),
        ])
    }
}
struct Symbol<'a>(&'a SymbolRef);
impl Record for Symbol<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        w.object(&[("key", &Key(&self.0.key)), ("snapshot", &self.0.snapshot)])
    }
}
struct Test<'a>(&'a TestIdentity);
impl Record for Test<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        match self.0 {
            TestIdentity::Symbol(symbol) => Symbol(symbol).write(w),
            TestIdentity::Example(example) => w.object(&[
                ("example", &example.example),
                ("owner", &Symbol(&example.owner)),
            ]),
        }
    }
}
struct Toolchain<'a>(&'a ToolchainIdentity);
impl Record for Toolchain<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        w.object(&[
            ("bridge_digest", &self.0.bridge_digest),
            ("bundle_digest", &self.0.bundle_digest),
            ("catalog_digest", &self.0.catalog_digest),
            ("compiler_digest", &self.0.compiler_digest),
        ])
    }
}
struct Body<'a>(&'a Payload);
impl Record for Body<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        w.object(&[
            ("byte_length", &(self.0.text.len() as u64)),
            ("sha256", &self.0.sha256),
        ])
    }
}
struct Configuration<'a>(&'a Configuration2);
impl Record for Configuration<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        w.object(&[
            ("byte_length", &(self.0.canonical.len() as u64)),
            ("catalog_digest", &self.0.catalog_digest),
            ("digest", &self.0.digest),
        ])
    }
}
struct Bytes<'a>(&'a [u8]);
impl Record for Bytes<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        w.array(self.0.iter().map(|b| u64::from(*b)))
    }
}
struct Root<'a>(&'a RootIdentity);
impl Record for Root<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        w.object(&[
            ("device", &self.0.device),
            ("inode", &self.0.inode),
            ("path", &Bytes(&self.0.path)),
        ])
    }
}
impl Record for OriginalSource2 {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        w.object(&[("file", &self.file), ("revision", &self.revision)])
    }
}
impl Record for Declaration2 {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        w.object(&[
            ("digest", &self.digest),
            ("end", &self.end),
            ("original", &self.original),
            ("source", &self.source),
            ("start", &self.start),
        ])
    }
}
struct ParameterRow<'a>(&'a Parameter);
impl Record for ParameterRow<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        w.object(&[("kind", &self.0.kind), ("label", &self.0.label)])
    }
}
struct Parameters<'a>(&'a [Parameter]);
impl Record for Parameters<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        w.array(self.0.iter().map(ParameterRow))
    }
}
struct Source<'a>(&'a SourceInput2);
impl Record for Source<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        let kind = match self.0.kind {
            SourceKind2::Module => "module",
            SourceKind2::Manifest => "manifest",
            SourceKind2::Example => "example",
        };
        w.object(&[
            ("byte_length", &(self.0.text.len() as u64)),
            ("digest", &self.0.digest),
            ("key", &self.0.key),
            ("kind", &kind),
            ("name", &self.0.name),
            ("original", &self.0.original),
        ])
    }
}
struct Sources<'a>(&'a [SourceInput2]);
impl Record for Sources<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        w.array(self.0.iter().map(Source))
    }
}
pub(super) struct Binding<'a>(pub &'a Binding2);
impl Record for Binding<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        let v = self.0;
        let assertion = match v.assertion {
            Assertion::Bool => "bool",
            Assertion::Rule => "rule",
            Assertion::Assessment => "assessment",
        };
        let engine = match v.engine {
            Engine::Native => "native",
            Engine::Reference => "reference",
        };
        w.object(&[
            ("assertion", &assertion),
            ("compiler_input", &Body(&v.compiler_input)),
            ("configuration", &Configuration(&v.configuration)),
            ("declaration", &v.declaration),
            ("engine", &engine),
            ("example_input", &v.example_input.as_ref().map(Body)),
            ("export_digest", &v.export_digest),
            ("identity_profile", &v.identity_profile),
            ("mappings", &v.mappings),
            ("parameters", &Parameters(&v.parameters)),
            ("root", &Root(&v.root)),
            ("root_manifest", &v.root_manifest),
            ("schema", &"rava.test-binding"),
            ("snapshot", &v.snapshot),
            ("sources", &Sources(v.sources.rows())),
            ("target", &v.target),
            ("test", &Test(&v.test)),
            ("toolchain", &Toolchain(&v.toolchain)),
            ("version", &2u64),
        ])
    }
}
struct Artifact<'a>(&'a ArtifactIdentity);
impl Record for Artifact<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        w.object(&[
            ("byte_length", &self.0.byte_length),
            ("sha256", &self.0.sha256),
        ])
    }
}
pub(super) struct Prepared<'a>(pub &'a str, pub &'a Option<ArtifactIdentity>);
impl Record for Prepared<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), EncodeError> {
        w.object(&[
            ("artifact", &self.1.as_ref().map(Artifact)),
            ("binding_digest", &self.0),
        ])
    }
}

pub(super) struct ExampleSource<'a> {
    pub(super) snapshot: &'a str,
    pub(super) owner: &'a SymbolKey,
    pub(super) example: &'a str,
}
impl Record for ExampleSource<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), EncodeError> {
        writer.object(&[
            ("example", &self.example),
            ("owner", &Key(self.owner)),
            ("snapshot", &self.snapshot),
        ])
    }
}
