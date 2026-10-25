//! Closed standard-module identities and substituted layouts shared by both engines.
use crate::{
    VerificationError, err,
    resources::{Pattern, Schema},
    verification::Check as V,
};
use rava_source::identity::{ModuleIdentity, SymbolKind};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

/// A bundled opaque carrier (Design 112, implementation notes): the public
/// type a Standard module exports as an alias of a private builtin kernel,
/// the runtime role of its values and their fields.
pub struct Carrier {
    pub domain: &'static str,
    pub alias: &'static str,
    /// `<domain>.<alias>`, spelled out so patterns can borrow it statically.
    pub public: &'static str,
    pub kernel: &'static str,
    pub role: u8,
    pub fields: &'static [(&'static str, &'static str)],
    /// Whether values compare for equality; nothing else is ever offered.
    pub equality: bool,
}
/// Every bundled carrier. A place that recognises a carrier reads this table.
pub const CARRIERS: &[Carrier] = &[
    Carrier {
        domain: "Rava.HttpServer",
        alias: "HttpListener",
        public: "Rava.HttpServer.HttpListener",
        kernel: "KernelHttpListener",
        role: crate::httpserver::LISTENER_ROLE,
        fields: &[("_storage", "Int")],
        equality: false,
    },
    Carrier {
        domain: "Rava.Http",
        alias: "Cookie",
        public: "Rava.Http.Cookie",
        kernel: "KernelCookie",
        role: 56,
        fields: &[("name", "String"), ("value", "String")],
        equality: true,
    },
    Carrier {
        domain: "Rava.Http",
        alias: "HeaderValue",
        public: "Rava.Http.HeaderValue",
        kernel: "KernelHeaderValue",
        role: 55,
        fields: &[("text", "String")],
        equality: true,
    },
    Carrier {
        domain: "Rava.Http",
        alias: "HeaderName",
        public: "Rava.Http.HeaderName",
        kernel: "KernelHeaderName",
        role: 54,
        fields: &[("text", "String")],
        equality: true,
    },
    Carrier {
        domain: "Rava.Url",
        alias: "Url",
        public: "Rava.Url.Url",
        kernel: "KernelUrl",
        role: 53,
        fields: &[("text", "String")],
        equality: true,
    },
    Carrier {
        domain: "Rava.Pattern",
        alias: "Pattern",
        public: "Rava.Pattern.Pattern",
        kernel: "KernelPattern",
        role: crate::patterns::PATTERN_ROLE,
        fields: &[("source", "String")],
        equality: true,
    },
    Carrier {
        domain: "Rava.Pattern",
        alias: "Replacement",
        public: "Rava.Pattern.Replacement",
        kernel: "KernelReplacement",
        role: crate::patterns::REPLACEMENT_ROLE,
        fields: &[("pattern", "Rava.Pattern.Pattern"), ("template", "String")],
        equality: true,
    },
    Carrier {
        domain: "Rava.Arguments",
        alias: "Arguments",
        public: "Rava.Arguments.Arguments",
        kernel: "KernelArguments",
        role: crate::arguments::ARGUMENTS_ROLE,
        fields: &[("values", "List<Bytes>")],
        equality: true,
    },
    Carrier {
        domain: "Rava.Random",
        alias: "Generator",
        public: "Rava.Random.Generator",
        kernel: "KernelGenerator",
        role: crate::random::GENERATOR_ROLE,
        fields: &[("seed", "Bytes"), ("position", "Nat")],
        equality: false,
    },
    Carrier {
        domain: "Rava.Environment",
        alias: "EnvironmentGrant",
        public: "Rava.Environment.EnvironmentGrant",
        kernel: "KernelEnvironmentGrant",
        role: crate::environment::ENVIRONMENT_GRANT_ROLE,
        fields: &[("_storage", "Int")],
        equality: false,
    },
    Carrier {
        domain: "Rava.IO",
        alias: "Deadline",
        public: "Rava.IO.Deadline",
        kernel: "KernelDeadline",
        role: crate::io::DEADLINE_ROLE,
        fields: &[("domain", "Int"), ("instant", "Int")],
        equality: false,
    },
    Carrier {
        domain: "Rava.Security",
        alias: "Digest",
        public: "Rava.Security.Digest",
        kernel: "KernelDigest",
        role: crate::security::DIGEST_ROLE,
        fields: &[("bytes", "Bytes")],
        equality: true,
    },
    Carrier {
        domain: "Rava.Security",
        alias: "Authenticator",
        public: "Rava.Security.Authenticator",
        kernel: "KernelAuthenticator",
        role: crate::security::AUTHENTICATOR_ROLE,
        fields: &[("bytes", "Bytes")],
        equality: false,
    },
    Carrier {
        domain: "Rava.Security",
        alias: "VerificationKey",
        public: "Rava.Security.VerificationKey",
        kernel: "KernelVerificationKey",
        role: crate::security::VERIFICATION_KEY_ROLE,
        fields: &[("bytes", "Bytes")],
        equality: true,
    },
    Carrier {
        domain: "Rava.Security",
        alias: "Signature",
        public: "Rava.Security.Signature",
        kernel: "KernelSignature",
        role: crate::security::SIGNATURE_ROLE,
        fields: &[("bytes", "Bytes")],
        equality: true,
    },
    Carrier {
        domain: "Rava.Security",
        alias: "SealedBytes",
        public: "Rava.Security.SealedBytes",
        kernel: "KernelSealedBytes",
        role: crate::security::SEALED_BYTES_ROLE,
        fields: &[("bytes", "Bytes")],
        equality: true,
    },
    Carrier {
        domain: "Rava.Security",
        alias: "PasswordRecord",
        public: "Rava.Security.PasswordRecord",
        kernel: "KernelPasswordRecord",
        role: crate::security::PASSWORD_RECORD_ROLE,
        fields: &[("bytes", "Bytes")],
        equality: false,
    },
    Carrier {
        domain: "Rava.Security",
        alias: "Identifier",
        public: "Rava.Security.Identifier",
        kernel: "KernelIdentifier",
        role: crate::security::IDENTIFIER_ROLE,
        fields: &[("bytes", "Bytes")],
        equality: true,
    },
    Carrier {
        domain: "Rava.Security",
        alias: "EntropyGrant",
        public: "Rava.Security.EntropyGrant",
        kernel: "KernelEntropyGrant",
        role: crate::security::ENTROPY_GRANT_ROLE,
        fields: &[("_storage", "Int")],
        equality: false,
    },
    Carrier {
        domain: "Rava.Security",
        alias: "SecretGrant",
        public: "Rava.Security.SecretGrant",
        kernel: "KernelSecretGrant",
        role: crate::security::SECRET_GRANT_ROLE,
        fields: &[("_storage", "Int")],
        equality: false,
    },
    Carrier {
        domain: "Rava.Security",
        alias: "SecretExportGrant",
        public: "Rava.Security.SecretExportGrant",
        kernel: "KernelSecretExportGrant",
        role: crate::security::SECRET_EXPORT_GRANT_ROLE,
        fields: &[("_storage", "Int")],
        equality: false,
    },
    Carrier {
        domain: "Rava.HttpClient",
        alias: "HttpGrant",
        public: "Rava.HttpClient.HttpGrant",
        kernel: "KernelHttpGrant",
        role: crate::httpclient::HTTP_GRANT_ROLE,
        fields: &[("_storage", "Int")],
        equality: false,
    },
    Carrier {
        domain: "Rava.Database",
        alias: "DatabaseGrant",
        public: "Rava.Database.DatabaseGrant",
        kernel: "KernelDatabaseGrant",
        role: crate::database::DATABASE_GRANT_ROLE,
        fields: &[("_storage", "Int")],
        equality: false,
    },
];
/// Standard modules that need a later language profile than 0.1 (Design 112). A module needs
/// the latest profile any module of its dependency closure needs (Design 129), so the modules
/// built on Rava.IO are listed too; a test holds this table to `stdlib/modules.json`.
/// Every other module is available to every profile.
pub const MODULE_PROFILES: &[(&str, crate::LanguageProfile)] = &[
    ("Rava.Console", crate::LanguageProfile::V0_2),
    ("Rava.Database", crate::LanguageProfile::V0_2),
    ("Rava.Decisions", crate::LanguageProfile::V0_2),
    ("Rava.Environment", crate::LanguageProfile::V0_2),
    ("Rava.Files", crate::LanguageProfile::V0_2),
    ("Rava.HttpClient", crate::LanguageProfile::V0_2),
    ("Rava.HttpServer", crate::LanguageProfile::V0_2),
    ("Rava.IO", crate::LanguageProfile::V0_2),
    ("Rava.Security", crate::LanguageProfile::V0_2),
    ("Rava.Time", crate::LanguageProfile::V0_2),
    ("Rava.Work", crate::LanguageProfile::V0_2),
];
/// The one alias each standard module is imported under: the library's own
/// examples, the guides and the editor's automatic imports all use it. A test holds this table
/// to `stdlib/modules.json`.
pub const MODULE_ALIASES: &[(&str, &str)] = &[
    ("Rava.Arguments", "Args"),
    ("Rava.Binary", "Binary"),
    ("Rava.Bytes", "Bytes"),
    ("Rava.Codec", "Codecs"),
    ("Rava.Console", "Console"),
    ("Rava.Csv", "Csv"),
    ("Rava.Database", "Database"),
    ("Rava.Decisions", "Decisions"),
    ("Rava.Environment", "Environment"),
    ("Rava.Failure", "Failures"),
    ("Rava.Files", "Files"),
    ("Rava.Http", "Http"),
    ("Rava.HttpClient", "HttpClient"),
    ("Rava.HttpServer", "HttpServer"),
    ("Rava.IO", "IO"),
    ("Rava.Json", "Jsons"),
    ("Rava.List", "Lists"),
    ("Rava.Mathematics", "Math"),
    ("Rava.Pattern", "Patterns"),
    ("Rava.Random", "Random"),
    ("Rava.Security", "Security"),
    ("Rava.Statistics", "Stats"),
    ("Rava.String", "Strings"),
    ("Rava.Summary", "Summaries"),
    ("Rava.Text", "Texts"),
    ("Rava.Time", "Times"),
    ("Rava.Toml", "Tomls"),
    ("Rava.Url", "Urls"),
    ("Rava.Work", "Work"),
];
/// The alias standard module `domain` is imported under.
pub fn module_alias(domain: &str) -> Option<&'static str> {
    MODULE_ALIASES
        .iter()
        .find(|(module, _)| *module == domain)
        .map(|(_, alias)| *alias)
}
/// The earliest language profile that may admit standard module `domain`.
pub fn module_profile(domain: &str) -> crate::LanguageProfile {
    MODULE_PROFILES
        .iter()
        .find(|(module, _)| *module == domain)
        .map_or(crate::LanguageProfile::V0_1, |(_, profile)| *profile)
}
/// The carrier whose kernel `kernel` a Standard module `domain` declares.
pub fn carrier(domain: &str, kernel: &str) -> Option<&'static Carrier> {
    CARRIERS
        .iter()
        .find(|carrier| carrier.domain == domain && carrier.kernel == kernel)
}
/// The carrier of runtime role `role`.
pub fn carrier_role(role: u8) -> Option<&'static Carrier> {
    CARRIERS.iter().find(|carrier| carrier.role == role)
}

fn mismatch() -> VerificationError {
    err(V::CollectionElementOrResultTypeMismatch)
}
fn spelling(p: &Pattern) -> String {
    if p.arguments.is_empty() {
        p.name.clone()
    } else {
        format!(
            "{}<{}>",
            p.name,
            p.arguments
                .iter()
                .map(spelling)
                .collect::<Vec<_>>()
                .join(",")
        )
    }
}
fn table() -> &'static serde_json::Value {
    static TABLE: OnceLock<serde_json::Value> = OnceLock::new();
    TABLE.get_or_init(|| {
        serde_json::from_slice(rava_stdlib::BRIDGE_BYTES).expect("verified bridge table")
    })
}
struct Validator<'a, S> {
    schema: &'a S,
    /// Type variables bound so far, shared by one operation's patterns.
    vars: BTreeMap<String, u32>,
    seen: BTreeSet<(Pattern, u32)>,
}
impl<S: Schema> Validator<'_, S> {
    fn record(
        &mut self,
        kind: u32,
        fields: &[(&str, Pattern)],
        depth: usize,
    ) -> Result<(), VerificationError> {
        let actual = self.schema.fields(kind).ok_or_else(mismatch)?;
        if self.schema.cases(kind).is_some() || actual.len() != fields.len() {
            return Err(mismatch());
        }
        for ((name, ty), (wanted, pattern)) in actual.iter().zip(fields) {
            if name != wanted {
                return Err(mismatch());
            }
            self.check(pattern, *ty, depth + 1)?;
        }
        Ok(())
    }
    fn variant(
        &mut self,
        kind: u32,
        cases: &[(&str, Option<Pattern>)],
        depth: usize,
    ) -> Result<(), VerificationError> {
        let actual = self.schema.cases(kind).ok_or_else(mismatch)?;
        if self.schema.fields(kind).is_some() || actual.len() != cases.len() {
            return Err(mismatch());
        }
        for ((name, ty), (wanted, pattern)) in actual.iter().zip(cases) {
            if name != wanted {
                return Err(mismatch());
            }
            match (ty, pattern) {
                (None, None) => {}
                (Some(ty), Some(p)) => self.check(p, *ty, depth + 1)?,
                _ => return Err(mismatch()),
            }
        }
        Ok(())
    }
    fn check(&mut self, p: &Pattern, k: u32, depth: usize) -> Result<(), VerificationError> {
        if depth > 128 || self.seen.len() >= 16384 {
            return Err(err(V::TypePatternBudgetExceeded));
        }
        if p.is_variable() {
            return match self.vars.get(&p.name) {
                Some(bound) if *bound == k => Ok(()),
                Some(_) => Err(mismatch()),
                None => {
                    self.vars.insert(p.name.clone(), k);
                    Ok(())
                }
            };
        }
        if !self.seen.insert((p.clone(), k)) {
            return Ok(());
        }
        let primitive = match p.name.as_str() {
            "Int" => Some(0),
            "Bool" => Some(1),
            "Unit" => Some(2),
            "Number" => Some(3),
            "String" => Some(4),
            _ => None,
        };
        if let Some(expected) = primitive {
            return if k == expected && p.arguments.is_empty() {
                Ok(())
            } else {
                Err(mismatch())
            };
        }
        if p.name.starts_with("Rava.") {
            return self.standard(p, k, depth);
        }
        let role = match p.name.as_str() {
            "Option" => 1,
            "Outcome" => 2,
            "Pair" => 3,
            "List" => 4,
            "Nat" => 6,
            "Index" => 7,
            "Position" => 8,
            "Dictionary" => 10,
            "DuplicateKey" => 17,
            "DataNode" => 18,
            "DataTree" => 19,
            "FiniteDecimal" => 20,
            "Json" => 36,
            _ => return self.core_shape(p, k),
        };
        let arity = match p.name.as_str() {
            "Outcome" | "Pair" | "Dictionary" => 2,
            "Option" | "List" | "DuplicateKey" => 1,
            _ => 0,
        };
        if self.schema.role(k) != role || p.arguments.len() != arity {
            return Err(mismatch());
        }
        let t = |name| Pattern::parse(name);
        match p.name.as_str() {
            "Option" => self.variant(
                k,
                &[("Present", Some(p.arguments[0].clone())), ("Absent", None)],
                depth,
            ),
            "Outcome" => self.variant(
                k,
                &[
                    ("Perfect", Some(p.arguments[0].clone())),
                    ("Imperfect", Some(p.arguments[1].clone())),
                ],
                depth,
            ),
            "Pair" => self.record(
                k,
                &[
                    ("left", p.arguments[0].clone()),
                    ("right", p.arguments[1].clone()),
                ],
                depth,
            ),
            "List" => {
                let cases = self.schema.cases(k).ok_or_else(mismatch)?;
                if cases.len() != 2 || cases[0] != ("Empty".into(), None) || cases[1].0 != "Cons" {
                    return Err(mismatch());
                }
                let link = cases[1].1.ok_or_else(mismatch)?;
                let fields = self.schema.fields(link).ok_or_else(mismatch)?;
                if self.schema.role(link) != 3
                    || fields.len() != 2
                    || fields[0].0 != "left"
                    || fields[1] != ("right".into(), k)
                {
                    return Err(mismatch());
                }
                self.check(&p.arguments[0], fields[0].1, depth + 1)
            }
            "Nat" => self.record(k, &[("value", t("Int"))], depth),
            "Index" | "Position" => self.record(k, &[("value", t("Nat"))], depth),
            "FiniteDecimal" => self.record(k, &[("value", t("Number"))], depth),
            "DuplicateKey" => self.record(k, &[("key", p.arguments[0].clone())], depth),
            "Dictionary" => self.record(
                k,
                &[(
                    "entries",
                    Pattern {
                        name: "List".into(),
                        arguments: vec![Pattern {
                            name: "Pair".into(),
                            arguments: p.arguments.clone(),
                        }],
                    },
                )],
                depth,
            ),
            "DataTree" | "Json" => self.record(k, &[("root", t("DataNode"))], depth),
            "DataNode" => self.variant(
                k,
                &[
                    ("NullNode", None),
                    ("BoolNode", Some(t("Bool"))),
                    ("NumberNode", Some(t("FiniteDecimal"))),
                    ("StringNode", Some(t("String"))),
                    ("ListNode", Some(t("List<DataNode>"))),
                    ("ObjectNode", Some(t("Dictionary<String,DataNode>"))),
                ],
                depth,
            ),
            _ => Err(mismatch()),
        }
    }
    /// A non-generic Core shape, such as Bytes, Duration, Clock, TaskAuthority or
    /// SafeDiagnostic, checked by its role, name and layout.
    fn core_shape(&mut self, p: &Pattern, k: u32) -> Result<(), VerificationError> {
        if p.name == "ArithmeticIssue" {
            let Some(rava_source::identity::InlineType::Named {
                declaration,
                arguments,
                opaque: false,
            }) = self.schema.type_form(k)
            else {
                return Err(mismatch());
            };
            if !p.arguments.is_empty()
                || !arguments.is_empty()
                || self.schema.role(k) != 0
                || declaration.module
                    != (ModuleIdentity::Core {
                        catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
                    })
                || declaration.kind != SymbolKind::Builtin
                || declaration.name != ["ArithmeticIssue"]
            {
                return Err(mismatch());
            }
            return self.variant(k, &[("DivisionByZero", None)], 0);
        }
        let shape = crate::resources::shape(&p.name)
            .filter(|shape| shape.generics.is_empty() && p.arguments.is_empty())
            .ok_or_else(mismatch)?;
        // Text is Core's own carrier, as in resource contracts (role 16).
        let role = match shape.kind {
            _ if shape.name == "Text" => 16,
            "opaque" => 33,
            "record" => 34,
            "variant" => 35,
            _ => return Err(mismatch()),
        };
        if self.schema.role(k) != role || self.schema.name(k) != shape.name {
            return Err(mismatch());
        }
        crate::resources::validate_shape(self.schema, k)
    }
    fn standard(&mut self, p: &Pattern, k: u32, depth: usize) -> Result<(), VerificationError> {
        let (domain, name) = p.name.rsplit_once('.').ok_or_else(mismatch)?;
        let nominal = self.schema.nominal(k).ok_or_else(mismatch)?;
        if nominal.declaration.module
            != (ModuleIdentity::Standard {
                bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                domain: domain.into(),
            })
            || nominal.arguments.len() != p.arguments.len()
        {
            return Err(mismatch());
        }
        for (argument, kind) in p.arguments.iter().zip(&nominal.arguments) {
            self.check(argument, *kind, depth + 1)?;
        }
        if let Some(carrier) = CARRIERS.iter().find(|carrier| carrier.public == p.name) {
            if nominal.declaration.kind != SymbolKind::Builtin
                || nominal.declaration.name != [carrier.kernel]
                || nominal.public
                || self.schema.role(k) != carrier.role
                || !p.arguments.is_empty()
            {
                return Err(mismatch());
            }
            let fields: Vec<(&str, Pattern)> = carrier
                .fields
                .iter()
                .map(|(name, ty)| (*name, Pattern::parse(ty)))
                .collect();
            return self.record(k, &fields, depth);
        }
        if nominal.declaration.name != [name] || !nominal.public || self.schema.role(k) != 0 {
            return Err(mismatch());
        }
        let signature = &table()["signature_table"];
        let layouts: Vec<_> = if let Some(modules) = signature["modules"].as_array() {
            modules
                .iter()
                .filter_map(|m| m["types"].as_array())
                .flatten()
                .collect()
        } else {
            signature["types"]
                .as_array()
                .into_iter()
                .flatten()
                .collect()
        };
        let expected = spelling(p);
        // A layout named exactly as the pattern, or a generic layout declared
        // once with its own parameters and instantiated by position (Design
        // 112): `Rava.IO.IOStop<W>` uses `Rava.IO.IOStop<E>` with E as W.
        let mut parameters = BTreeMap::new();
        let layout = match layouts
            .iter()
            .find(|l| l["name"].as_str() == Some(&expected))
        {
            Some(layout) => *layout,
            None => layouts
                .iter()
                .find_map(|l| {
                    let declared = Pattern::try_parse(l["name"].as_str()?).ok()?;
                    let generic = declared.name == p.name
                        && !declared.arguments.is_empty()
                        && declared.arguments.len() == p.arguments.len()
                        && declared.arguments.iter().all(Pattern::is_variable);
                    generic.then(|| {
                        parameters = declared
                            .arguments
                            .iter()
                            .map(|formal| formal.name.clone())
                            .zip(p.arguments.iter().cloned())
                            .collect();
                        *l
                    })
                })
                .ok_or_else(mismatch)?,
        };
        let member = |text: &str| {
            Ok::<_, VerificationError>(Pattern::try_parse(text)?.substitute(&parameters))
        };
        let record = match layout["kind"].as_str() {
            Some("record") => true,
            Some("variant") => false,
            _ => return Err(mismatch()),
        };
        if nominal.declaration.kind
            != if record {
                SymbolKind::Record
            } else {
                SymbolKind::Variant
            }
        {
            return Err(mismatch());
        }
        let members = layout[if record { "fields" } else { "cases" }]
            .as_array()
            .ok_or_else(mismatch)?;
        if record {
            let fields = members
                .iter()
                .map(|m| {
                    Ok((
                        m["name"].as_str().ok_or_else(mismatch)?,
                        member(m["type"].as_str().ok_or_else(mismatch)?)?,
                    ))
                })
                .collect::<Result<Vec<_>, VerificationError>>()?;
            self.record(k, &fields, depth)
        } else {
            let cases = members
                .iter()
                .map(|m| {
                    Ok((
                        m["name"].as_str().ok_or_else(mismatch)?,
                        m["payload"].as_str().map(member).transpose()?,
                    ))
                })
                .collect::<Result<Vec<_>, VerificationError>>()?;
            self.variant(k, &cases, depth)
        }
    }
}
pub fn validate_pattern<S: Schema>(
    schema: &S,
    pattern: &Pattern,
    kind: u32,
) -> Result<(), VerificationError> {
    Validator {
        schema,
        vars: BTreeMap::new(),
        seen: BTreeSet::new(),
    }
    .check(pattern, kind, 0)
}

/// Validate a bundled operation's parameters and result together, so each
/// type variable binds one kind across all of them (Design 112, increment 4).
pub fn validate_operation_patterns<S: Schema>(
    schema: &S,
    operation: &crate::resources::Operation,
    args: &[u32],
    out: u32,
) -> Result<(), VerificationError> {
    if args.len() != operation.parameters.len() {
        return Err(err(V::CollectionArgumentCountMismatch));
    }
    let mut validator = Validator {
        schema,
        vars: BTreeMap::new(),
        seen: BTreeSet::new(),
    };
    for ((_, pattern), kind) in operation.parameters.iter().zip(args) {
        validator.check(&Pattern::parse(pattern), *kind, 0)?;
    }
    validator.check(&Pattern::parse(operation.result), out, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NominalIdentity;
    use rava_source::identity::SymbolKey;
    use std::collections::BTreeMap;
    #[derive(Clone, Default)]
    struct Shapes {
        names: BTreeMap<u32, String>,
        roles: BTreeMap<u32, u8>,
        fields: BTreeMap<u32, Vec<(String, u32)>>,
        nominals: BTreeMap<u32, NominalIdentity>,
    }
    impl Schema for Shapes {
        fn nominal(&self, k: u32) -> Option<NominalIdentity> {
            self.nominals.get(&k).cloned()
        }
        fn name(&self, k: u32) -> String {
            self.names.get(&k).cloned().unwrap_or_default()
        }
        fn role(&self, k: u32) -> u8 {
            self.roles.get(&k).copied().unwrap_or(0)
        }
        fn fields(&self, k: u32) -> Option<Vec<(String, u32)>> {
            self.fields.get(&k).cloned()
        }
        fn cases(&self, _: u32) -> Option<Vec<(String, Option<u32>)>> {
            None
        }
    }
    fn limits() -> Shapes {
        let mut s = Shapes::default();
        s.roles.insert(10, 6);
        s.fields.insert(10, vec![("value".into(), 0)]);
        s.names.insert(11, "RavaData17".into());
        s.fields.insert(
            11,
            [
                "maximum_nodes",
                "maximum_depth",
                "maximum_string_bytes",
                "maximum_number_bits",
            ]
            .into_iter()
            .map(|n| (n.into(), 10))
            .collect(),
        );
        s.nominals.insert(
            11,
            NominalIdentity {
                declaration: SymbolKey {
                    module: ModuleIdentity::Standard {
                        bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                        domain: "Rava.Codec".into(),
                    },
                    kind: SymbolKind::Record,
                    name: vec!["TreeLimits".into()],
                },
                arguments: vec![],
                public: true,
            },
        );
        s
    }
    #[test]
    fn identity_uses_declaration_and_layout_instead_of_display() {
        let mut s = limits();
        let p = Pattern::parse("Rava.Codec.TreeLimits");
        assert!(validate_pattern(&s, &p, 11).is_ok());
        s.names.insert(11, "anything".into());
        assert!(validate_pattern(&s, &p, 11).is_ok());
        s.fields.get_mut(&11).unwrap().swap(0, 1);
        assert!(validate_pattern(&s, &p, 11).is_err());
    }
    #[test]
    fn rejects_project_wrong_bundle_missing_origin_and_generic_arguments() {
        let p = Pattern::parse("Rava.Codec.TreeLimits");
        for mode in 0..6 {
            let mut s = limits();
            let n = s.nominals.get_mut(&11).unwrap();
            match mode {
                0 => {
                    n.declaration.module = ModuleIdentity::Project {
                        domain: "Rava.Codec".into(),
                    }
                }
                1 => {
                    n.declaration.module = ModuleIdentity::Standard {
                        bundle_digest: "0".repeat(64),
                        domain: "Rava.Codec".into(),
                    }
                }
                2 => n.arguments.push(0),
                3 => n.public = false,
                4 => n.declaration.kind = SymbolKind::Variant,
                _ => {
                    s.nominals.clear();
                }
            }
            assert!(validate_pattern(&s, &p, 11).is_err(), "mode {mode}");
        }
    }
    #[test]
    fn checks_nested_core_wrappers_and_generic_arity() {
        let mut s = limits();
        s.roles.insert(12, 7);
        s.fields.insert(12, vec![("value".into(), 10)]);
        assert!(validate_pattern(&s, &Pattern::parse("Index"), 12).is_ok());
        s.fields.get_mut(&10).unwrap()[0].1 = 1;
        assert!(validate_pattern(&s, &Pattern::parse("Index"), 12).is_err());
        assert!(validate_pattern(&s, &Pattern::parse("Int<Bool>"), 0).is_err());
    }

    #[test]
    fn every_carrier_names_its_public_type_and_has_a_distinct_role() {
        for entry in CARRIERS {
            assert_eq!(entry.public, format!("{}.{}", entry.domain, entry.alias));
            assert_eq!(
                carrier_role(entry.role).map(|c| c.public),
                Some(entry.public)
            );
            assert_eq!(
                carrier(entry.domain, entry.kernel).map(|c| c.public),
                Some(entry.public)
            );
        }
    }
}

#[cfg(test)]
mod alias_tests {
    /// Every standard module has exactly one alias, and every alias names a module.
    #[test]
    fn every_standard_module_has_one_alias() {
        let registry: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../stdlib/modules.json"
        )))
        .unwrap();
        let domains = registry["modules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|module| module["domain"].as_str().unwrap())
            .collect::<std::collections::BTreeSet<_>>();
        let aliased = super::MODULE_ALIASES
            .iter()
            .map(|(domain, _)| *domain)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(domains, aliased);
        let aliases = super::MODULE_ALIASES
            .iter()
            .map(|(_, alias)| *alias)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(aliases.len(), super::MODULE_ALIASES.len());
    }
}
