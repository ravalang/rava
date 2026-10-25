//! Canonical identity serialization shared by the build generator and its tests.
use serde_json::Value;
use sha2::{Digest, Sha256};

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn canonical(value: &Value) -> Vec<u8> {
    fn string(value: &str, output: &mut String) {
        for character in serde_json::to_string(value).expect("JSON string").chars() {
            if character.is_ascii() {
                output.push(character);
            } else {
                use std::fmt::Write;
                for unit in character.encode_utf16(&mut [0; 2]) {
                    write!(output, "\\u{unit:04x}").expect("String write");
                }
            }
        }
    }
    fn write(value: &Value, output: &mut String) {
        match value {
            Value::Null => output.push_str("null"),
            Value::Bool(value) => output.push_str(if *value { "true" } else { "false" }),
            Value::Number(value) => {
                assert!(
                    value.is_i64() || value.is_u64(),
                    "identity counts are integers"
                );
                output.push_str(&value.to_string());
            }
            Value::String(value) => string(value, output),
            Value::Array(values) => {
                output.push('[');
                for (index, value) in values.iter().enumerate() {
                    if index != 0 {
                        output.push(',');
                    }
                    write(value, output);
                }
                output.push(']');
            }
            Value::Object(values) => {
                output.push('{');
                let mut values = values.iter().collect::<Vec<_>>();
                values.sort_unstable_by_key(|(left, _)| *left);
                for (index, (key, value)) in values.into_iter().enumerate() {
                    assert!(key.is_ascii(), "identity object keys are ASCII");
                    if index != 0 {
                        output.push(',');
                    }
                    string(key, output);
                    output.push(':');
                    write(value, output);
                }
                output.push('}');
            }
        }
    }
    let mut output = String::new();
    write(value, &mut output);
    output.push('\n');
    output.into_bytes()
}

/// Reject repeated object keys before serde_json can replace their first values.
pub fn value(bytes: &[u8]) -> Value {
    use serde::{
        Deserialize, Deserializer,
        de::{self, MapAccess, SeqAccess, Visitor},
    };
    struct Strict(Value);
    impl<'de> Deserialize<'de> for Strict {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct StrictVisitor;
            impl<'de> Visitor<'de> for StrictVisitor {
                type Value = Strict;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("identity JSON")
                }
                fn visit_bool<E: de::Error>(self, v: bool) -> Result<Strict, E> {
                    Ok(Strict(v.into()))
                }
                fn visit_i64<E: de::Error>(self, v: i64) -> Result<Strict, E> {
                    Ok(Strict(v.into()))
                }
                fn visit_u64<E: de::Error>(self, v: u64) -> Result<Strict, E> {
                    Ok(Strict(v.into()))
                }
                fn visit_str<E: de::Error>(self, v: &str) -> Result<Strict, E> {
                    Ok(Strict(v.into()))
                }
                fn visit_none<E: de::Error>(self) -> Result<Strict, E> {
                    Ok(Strict(Value::Null))
                }
                fn visit_unit<E: de::Error>(self) -> Result<Strict, E> {
                    Ok(Strict(Value::Null))
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Strict, A::Error> {
                    let mut values = Vec::new();
                    while let Some(Strict(value)) = sequence.next_element()? {
                        values.push(value);
                    }
                    Ok(Strict(Value::Array(values)))
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Strict, A::Error> {
                    let mut values = serde_json::Map::new();
                    while let Some((key, Strict(value))) = map.next_entry::<String, Strict>()? {
                        if values.insert(key.clone(), value).is_some() {
                            return Err(de::Error::custom(format!(
                                "duplicate identity field: {key}"
                            )));
                        }
                    }
                    Ok(Strict(Value::Object(values)))
                }
            }
            deserializer.deserialize_any(StrictVisitor)
        }
    }
    serde_json::from_slice::<Strict>(bytes)
        .expect("identity input must be strict JSON")
        .0
}

pub fn fields(value: &Value, expected: &[&str]) {
    let object = value.as_object().expect("identity object");
    assert_eq!(
        object.len(),
        expected.len(),
        "unknown or missing identity fields"
    );
    assert!(expected.iter().all(|name| object.contains_key(*name)));
}

pub fn relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', '\0'])
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

pub fn identity_row(row: &Value) {
    assert!(
        row["bytes"]
            .as_u64()
            .is_some_and(|n| n > 0 && n <= 4 * 1024 * 1024),
        "invalid pinned input size"
    );
    let hash = row["sha256"].as_str().expect("pinned digest");
    assert!(
        hash.len() == 64
            && hash
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)),
        "invalid pinned digest"
    );
    assert!(
        row["url"]
            .as_str()
            .is_some_and(|url| url.starts_with("https://")),
        "invalid pinned source URL"
    );
}

pub fn signatures(value: &Value) {
    use std::collections::{BTreeMap, BTreeSet};
    fields(value, &["bridge_schema", "modules"]);
    assert_eq!(value["bridge_schema"], 2);
    let modules = value["modules"].as_array().expect("bridge modules");
    assert_eq!(
        modules
            .iter()
            .map(|m| m["module"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "Rava.Arguments",
            "Rava.Binary",
            "Rava.Bytes",
            "Rava.Codec",
            "Rava.Console",
            "Rava.Csv",
            "Rava.Database",
            "Rava.Decisions",
            "Rava.Environment",
            "Rava.Failure",
            "Rava.Files",
            "Rava.Http",
            "Rava.HttpClient",
            "Rava.HttpServer",
            "Rava.IO",
            "Rava.Json",
            "Rava.List",
            "Rava.Mathematics",
            "Rava.Pattern",
            "Rava.Random",
            "Rava.Security",
            "Rava.Statistics",
            "Rava.String",
            "Rava.Summary",
            "Rava.Text",
            "Rava.Time",
            "Rava.Toml",
            "Rava.Url",
            "Rava.Work"
        ]
    );
    let mut codes = BTreeSet::new();
    let mut types = BTreeMap::new();
    let mut references = Vec::new();
    for module in modules {
        fields(module, &["module", "operations", "types"]);
        let domain = module["module"].as_str().unwrap();
        let mut previous = 0;
        let mut names = BTreeSet::new();
        let ops = module["operations"].as_array().expect("operations");
        let expected_codes: Vec<u64> = match domain {
            "Rava.Arguments" => (133..=135).collect(),
            "Rava.Binary" => (279..=286).collect(),
            "Rava.Bytes" => (226..=234).collect(),
            "Rava.Time" => (358..=380).collect(),
            "Rava.Console" => (352..=357).chain(388..=393).collect(),
            "Rava.Files" => (328..=351).chain(381..=386).chain(394..=398).collect(),
            "Rava.Toml" => (326..=327).collect(),
            "Rava.Csv" => (324..=325).collect(),
            "Rava.Codec" => (136..=137).collect(),
            "Rava.Json" => (138..=139).collect(),
            "Rava.List" => (236..=237).collect(),
            "Rava.Statistics" => (271..=278).collect(),
            "Rava.Mathematics" => (238..=270).collect(),
            "Rava.Pattern" => (287..=299).collect(),
            "Rava.Url" => (300..=314).collect(),
            "Rava.Http" => (315..=323).collect(),
            "Rava.HttpClient" => (403..=417).chain(459..=463).collect(),
            "Rava.HttpServer" => (444..=458).chain(464..=468).collect(),
            "Rava.Database" => (418..=440).collect(),
            "Rava.Decisions" => (442..=443).collect(),
            "Rava.Random" => (140..=141).collect(),
            "Rava.Environment" => vec![142, 387],
            "Rava.IO" => [143].into_iter().chain(149..=154).collect(),
            "Rava.Work" => (144..=147).collect(),
            "Rava.Security" => (158..=199).collect(),
            "Rava.String" => (117..=132).chain(200..=225).chain([399]).collect(),
            "Rava.Summary" => vec![471],
            "Rava.Text" => vec![235, 469],
            _ => vec![],
        };
        assert_eq!(
            ops.iter()
                .map(|op| op["code"].as_u64().unwrap())
                .collect::<Vec<_>>(),
            expected_codes
        );
        for operation in ops {
            fields(
                operation,
                &[
                    "code",
                    "effects",
                    "intrinsic",
                    "name",
                    "parameters",
                    "result",
                ],
            );
            let code = operation["code"].as_u64().expect("operation code");
            assert!(code > previous && codes.insert(code));
            previous = code;
            // Effects are known names in bit order; the contract below pins them.
            let effects = operation["effects"].as_array().expect("operation effects");
            let ordinals = effects
                .iter()
                .map(|effect| {
                    KNOWN_EFFECTS
                        .iter()
                        .position(|known| Some(*known) == effect.as_str())
                        .expect("known effect")
                })
                .collect::<Vec<_>>();
            assert!(ordinals.windows(2).all(|pair| pair[0] < pair[1]));
            let name = operation["name"].as_str().unwrap();
            assert!(
                name.split(' ').all(|p| !p.is_empty()
                    && p.bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()))
                    && names.insert(name)
            );
            assert_eq!(
                operation["intrinsic"],
                format!(
                    "_rava_{}_{}",
                    domain.strip_prefix("Rava.").unwrap().to_ascii_lowercase(),
                    name.replace(' ', "_")
                )
            );
            references.push(operation["result"].as_str().unwrap());
            let parameters = operation["parameters"].as_array().unwrap();
            assert!(parameters.len() <= 5);
            let mut labels = BTreeSet::new();
            for parameter in parameters {
                fields(parameter, &["label", "type"]);
                let label = parameter["label"].as_str().unwrap();
                assert!(!label.is_empty() && labels.insert(label));
                references.push(parameter["type"].as_str().unwrap());
            }
        }
        let mut previous = "";
        for layout in module["types"].as_array().unwrap() {
            let name = layout["name"].as_str().unwrap();
            assert!(
                name.starts_with(&format!("{domain}."))
                    && name > previous
                    && types.insert(name, layout).is_none()
            );
            previous = name;
            let record = match layout["kind"].as_str() {
                Some("record") => true,
                Some("variant") => false,
                Some("opaque") => {
                    // The bundled carriers (Design 112): public type and kernel.
                    fields(layout, &["kind", "name", "binding"]);
                    let kernel = match name {
                        "Rava.Arguments.Arguments" => "KernelArguments",
                        "Rava.Pattern.Pattern" => "KernelPattern",
                        "Rava.Pattern.Replacement" => "KernelReplacement",
                        "Rava.Url.Url" => "KernelUrl",
                        "Rava.Http.HeaderName" => "KernelHeaderName",
                        "Rava.Http.HeaderValue" => "KernelHeaderValue",
                        "Rava.Http.Cookie" => "KernelCookie",
                        "Rava.Random.Generator" => "KernelGenerator",
                        "Rava.Environment.EnvironmentGrant" => "KernelEnvironmentGrant",
                        "Rava.HttpClient.HttpGrant" => "KernelHttpGrant",
                        "Rava.HttpServer.HttpListener" => "KernelHttpListener",
                        "Rava.Database.DatabaseGrant" => "KernelDatabaseGrant",
                        "Rava.IO.Deadline" => "KernelDeadline",
                        "Rava.Security.Authenticator" => "KernelAuthenticator",
                        "Rava.Security.Digest" => "KernelDigest",
                        "Rava.Security.Identifier" => "KernelIdentifier",
                        "Rava.Security.PasswordRecord" => "KernelPasswordRecord",
                        "Rava.Security.SealedBytes" => "KernelSealedBytes",
                        "Rava.Security.Signature" => "KernelSignature",
                        "Rava.Security.VerificationKey" => "KernelVerificationKey",
                        "Rava.Security.EntropyGrant" => "KernelEntropyGrant",
                        "Rava.Security.SecretGrant" => "KernelSecretGrant",
                        "Rava.Security.SecretExportGrant" => "KernelSecretExportGrant",
                        _ => panic!("unknown bundled carrier {name}"),
                    };
                    assert_eq!(layout["binding"], kernel);
                    continue;
                }
                _ => panic!("unknown type layout"),
            };
            let member = if record { "fields" } else { "cases" };
            fields(layout, &["kind", "name", member]);
            let members = layout[member].as_array().unwrap();
            assert!(!members.is_empty());
            let mut names = BTreeSet::new();
            for item in members {
                let key = if record { "type" } else { "payload" };
                fields(item, &["name", key]);
                let name = item["name"].as_str().unwrap();
                assert!(!name.is_empty() && names.insert(name));
                if let Some(ty) = item[key].as_str() {
                    references.push(ty);
                } else {
                    assert!(!record && item[key].is_null());
                }
            }
        }
    }
    // 148 is `run workers`, which lowers to a Core operation of its own; 400 to 402 and 441
    // are internal operations with no bundled signature.
    assert_eq!(
        codes,
        (117..=147)
            .chain(149..=154)
            .chain(158..=199)
            .chain(200..=399)
            .chain(403..=440)
            .chain(442..=469)
            .chain([471])
            .collect()
    );
    /// Each generic layout's base name and parameter count: a layout named
    /// with distinct single-letter parameters, such as `Rava.IO.IOStop<E>`,
    /// is declared once and instantiated by position (Design 112).
    fn generic(name: &str) -> Option<(&str, usize)> {
        let (base, body) = name.split_once('<')?;
        let parameters = body.strip_suffix('>')?.split(',').collect::<Vec<_>>();
        let distinct = parameters.iter().collect::<BTreeSet<_>>().len() == parameters.len();
        (distinct
            && parameters
                .iter()
                .all(|p| p.len() == 1 && p.as_bytes()[0].is_ascii_uppercase()))
        .then_some((base, parameters.len()))
    }
    let mut generics = BTreeMap::new();
    for name in types.keys() {
        if let Some((base, arity)) = generic(name) {
            assert!(
                generics.insert(base, arity).is_none(),
                "generic layout {base} is declared twice"
            );
        }
    }
    fn ty(
        text: &str,
        types: &BTreeMap<&str, &Value>,
        generics: &BTreeMap<&str, usize>,
        depth: usize,
    ) {
        assert!(
            !text.is_empty() && text.len() <= 16384 && depth <= 128,
            "type budget"
        );
        let (name, body) = text.split_once('<').map_or((text, None), |(name, body)| {
            (name, Some(body.strip_suffix('>').expect("type close")))
        });
        assert!(name.split('.').all(|p|!p.is_empty() && p.bytes().all(|c|c.is_ascii_alphanumeric() || c==b'_')));
        let mut args = Vec::new();
        if let Some(body) = body {
            let mut nesting = 0usize;
            let mut start = 0;
            for (index, b) in body.bytes().enumerate() {
                match b {
                    b'<' => nesting += 1,
                    b'>' => nesting = nesting.checked_sub(1).expect("type nesting"),
                    b',' if nesting == 0 => {
                        args.push(&body[start..index]);
                        start = index + 1;
                    }
                    _ => {}
                }
            }
            assert_eq!(nesting, 0);
            args.push(&body[start..]);
        }
        if name.starts_with("Rava.") {
            assert!(
                types.contains_key(text) || generics.get(name) == Some(&args.len()),
                "undeclared bridge type {text}"
            );
        } else {
            let arity = match name {
                "Int" | "Bool" | "Unit" | "Number" | "String" | "Nat" | "Index" | "Bytes"
                | "DataTree" | "Json" | "Duration" | "Clock" | "SafeDiagnostic" | "Text"
                | "FiniteDecimal" | "ArithmeticIssue" | "RoundingMode" | "Float64"
                | "RelativePath" | "PathIssue" | "FileRead" | "FileWrite" | "FileReadIssue"
                | "FileWriteIssue" | "CloseIssue" | "WriteReceipt" | "Persistence" | "Instant"
                | "Console" | "CivilTime" | "CalendarContext" | "CalendarIssue" | "GapPolicy"
                | "OverlapPolicy" | "MonthEndPolicy" | "ProviderGrant" | "ServiceProvenance"
                | "RetryAdvice" | "CommitState" | "SummaryStyle" | "SummaryLength" | "Summary"
                | "TextProvider" | "TextServiceIssue" => 0,
                // A type variable of a generic operation (Design 112).
                variable if variable.len() == 1 && variable.as_bytes()[0].is_ascii_uppercase() => 0,
                "Option" | "List" | "DuplicateKey" => 1,
                "Outcome" | "Pair" | "Dictionary" => 2,
                _ => panic!("unknown Core dependency {name}"),
            };
            assert_eq!(args.len(), arity);
        }
        for arg in args {
            ty(arg, types, generics, depth + 1);
        }
    }
    for name in types.keys() {
        ty(name, &types, &generics, 0);
    }
    for reference in references {
        ty(reference, &types, &generics, 0);
    }
    assert!(
        value == &bridge_contract(),
        "closed bridge contract changed"
    );
}

/// Effect names by bit, as `rava_core::EFFECT_NAMES` lists them; this crate
/// cannot depend on rava-core.
const KNOWN_EFFECTS: [&str; 10] = [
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
];

/// Build-time contract independent of the supplied JSON. This table cannot
/// depend on rava-core, which itself consumes the generated bundle identity.
/// Core descriptor parity is checked separately against the same JSON input.
fn bridge_contract() -> Value {
    fn operation(
        code: u64,
        module: &str,
        name: &str,
        parameters: &[(&str, &str)],
        result: &str,
    ) -> Value {
        serde_json::json!({
            "code": code,
            "effects": [],
            "intrinsic": format!("_rava_{}_{}", module.to_ascii_lowercase(), name.replace(' ', "_")),
            "name": name,
            "parameters": parameters.iter().map(|(label, ty)| serde_json::json!({"label": label, "type": ty})).collect::<Vec<_>>(),
            "result": result,
        })
    }
    /// The operation with its declared effects (language 0.0.2 operations).
    fn requiring(mut operation: Value, effects: &[&str]) -> Value {
        operation["effects"] = serde_json::json!(effects);
        operation
    }
    fn record(name: &str, fields: &[(&str, &str)]) -> Value {
        serde_json::json!({
            "kind": "record", "name": name,
            "fields": fields.iter().map(|(name, ty)| serde_json::json!({"name": name, "type": ty})).collect::<Vec<_>>(),
        })
    }
    fn variant(name: &str, cases: &[(&str, Option<&str>)]) -> Value {
        serde_json::json!({
            "kind": "variant", "name": name,
            "cases": cases.iter().map(|(name, payload)| serde_json::json!({"name": name, "payload": payload})).collect::<Vec<_>>(),
        })
    }
    macro_rules! op {
        ($code:literal, $module:literal, $name:literal, [$($label:literal => $ty:literal),*], $result:literal) => {
            operation($code, $module, $name, &[$(($label, $ty)),*], $result)
        };
    }
    let mut contract = serde_json::json!({
                    "bridge_schema": 2,
                    "modules": [
                        {
                            "module": "Rava.Arguments",
                            "operations": [
                                op!(133, "Arguments", "arguments", ["from" => "List<Bytes>"], "Outcome<Rava.Arguments.Arguments,Rava.Arguments.ArgumentIssue>"),
                                op!(134, "Arguments", "argument bytes", ["from" => "Rava.Arguments.Arguments"], "List<Bytes>"),
                                op!(135, "Arguments", "argument strings", ["from" => "Rava.Arguments.Arguments"], "Outcome<List<String>,Rava.Arguments.ArgumentIssue>"),
                            ],
                            "types": [
                                variant("Rava.Arguments.ArgumentIssue", &[
                                    ("TooMany", None), ("TooLarge", None),
                                    ("ContainsNul", Some("Index")), ("InvalidEncoding", Some("Index")),
                                ]),
                                {"kind": "opaque", "name": "Rava.Arguments.Arguments", "binding": "KernelArguments"},
                            ],
                        },
                        { "module": "Rava.Binary", "operations": [
            op!(279, "Binary", "encode hex", ["from" => "Bytes", "lettercase" => "Rava.Binary.HexCase"], "String"),
            op!(280, "Binary", "decode hex", ["from" => "String"], "Outcome<Bytes,Rava.Binary.HexIssue>"),
            op!(281, "Binary", "encode base64", ["from" => "Bytes", "alphabet" => "Rava.Binary.Base64Alphabet", "padding" => "Rava.Binary.Base64Padding"], "String"),
            op!(282, "Binary", "decode base64", ["from" => "String", "alphabet" => "Rava.Binary.Base64Alphabet", "padding" => "Rava.Binary.Base64Padding"], "Outcome<Bytes,Rava.Binary.Base64Issue>"),
            op!(283, "Binary", "write integer", ["value" => "Int", "width" => "Rava.Binary.IntegerWidth", "signedness" => "Rava.Binary.Signedness", "order" => "Rava.Binary.ByteOrder"], "Outcome<Bytes,Rava.Binary.IntegerEncodingIssue>"),
            op!(284, "Binary", "read integer", ["from" => "Bytes", "width" => "Rava.Binary.IntegerWidth", "signedness" => "Rava.Binary.Signedness", "order" => "Rava.Binary.ByteOrder"], "Outcome<Int,Rava.Binary.BinarySizeIssue>"),
            op!(285, "Binary", "write float", ["value" => "Float64", "order" => "Rava.Binary.ByteOrder"], "Bytes"),
            op!(286, "Binary", "read float", ["from" => "Bytes", "order" => "Rava.Binary.ByteOrder"], "Outcome<Float64,Rava.Binary.BinarySizeIssue>")
            ], "types": [
            variant("Rava.Binary.Base64Alphabet", &[("Standard", None), ("UrlSafe", None)]),
            variant("Rava.Binary.Base64Issue", &[("InvalidScalar", Some("Index")), ("InvalidPadding", Some("Index")), ("InvalidLength", None), ("NonCanonicalBits", Some("Index"))]),
            variant("Rava.Binary.Base64Padding", &[("Padded", None), ("Unpadded", None)]),
            record("Rava.Binary.BinarySize", &[("expected", "Nat"), ("actual", "Nat")]),
            variant("Rava.Binary.BinarySizeIssue", &[("WrongSize", Some("Rava.Binary.BinarySize"))]),
            variant("Rava.Binary.ByteOrder", &[("BigEndian", None), ("LittleEndian", None)]),
            variant("Rava.Binary.HexCase", &[("Lower", None), ("Upper", None)]),
            variant("Rava.Binary.HexIssue", &[("InvalidScalar", Some("Index")), ("OddLength", None)]),
            variant("Rava.Binary.IntegerEncodingIssue", &[("OutOfRange", None)]),
            variant("Rava.Binary.IntegerWidth", &[("Bits8", None), ("Bits16", None), ("Bits32", None), ("Bits64", None), ("Bits128", None)]),
            variant("Rava.Binary.Signedness", &[("Unsigned", None), ("Signed", None)])
            ]},
                        {
                            "module": "Rava.Bytes",
                            "operations": [
                                op!(226, "Bytes", "byte count", ["of" => "Bytes"], "Nat"),
                                op!(227, "Bytes", "byte at", ["in" => "Bytes", "at" => "Index"], "Option<Nat>"),
                                op!(228, "Bytes", "slice bytes", ["from" => "Bytes", "range" => "Rava.Bytes.ByteRange"], "Outcome<Bytes,Rava.Bytes.ByteRangeIssue>"),
                                op!(229, "Bytes", "bytes", ["from" => "List<Nat>"], "Outcome<Bytes,Rava.Bytes.ByteValueIssue>"),
                                op!(230, "Bytes", "byte list", ["of" => "Bytes"], "List<Nat>"),
                                op!(231, "Bytes", "concatenate bytes", ["left" => "Bytes", "right" => "Bytes"], "Bytes"),
                                op!(232, "Bytes", "find bytes", ["in" => "Bytes", "matching" => "Bytes", "starting" => "Index"], "Outcome<Option<Rava.Bytes.ByteRange>,Rava.Bytes.ByteSearchIssue>"),
                                op!(233, "Bytes", "decode utf8 lossy", ["from" => "Bytes"], "String"),
                                op!(234, "Bytes", "decode utf8 chunk", ["from" => "Bytes", "using" => "Rava.Bytes.Utf8Decoder"], "Outcome<Rava.Bytes.DecodedChunk,Rava.Bytes.Utf8ChunkIssue>"),
                            ],
                            "types": [
                                record("Rava.Bytes.ByteRange", &[("start", "Index"), ("until", "Index")]),
                                variant("Rava.Bytes.ByteRangeIssue", &[("ReversedRange", Some("Rava.Bytes.ReversedByteRange")), ("OutsideBytes", Some("Rava.Bytes.OutsideByteRange"))]),
                                variant("Rava.Bytes.ByteSearchIssue", &[("SearchStartOutsideBytes", Some("Rava.Bytes.OutsideByteSearch"))]),
                                variant("Rava.Bytes.ByteValueIssue", &[("OutOfRange", Some("Rava.Bytes.InvalidByteValue"))]),
                                record("Rava.Bytes.DecodedChunk", &[("decoded", "String"), ("decoder", "Rava.Bytes.Utf8Decoder")]),
                                record("Rava.Bytes.InvalidByteValue", &[("at", "Index"), ("value", "Nat")]),
                                record("Rava.Bytes.MalformedUtf8Chunk", &[("decoded", "String"), ("at", "Index"), ("invalid", "Nat"), ("pending", "Nat")]),
                                record("Rava.Bytes.OutsideByteRange", &[("start", "Index"), ("until", "Index"), ("length", "Nat")]),
                                record("Rava.Bytes.OutsideByteSearch", &[("start", "Index"), ("length", "Nat")]),
                                record("Rava.Bytes.ReversedByteRange", &[("start", "Index"), ("until", "Index")]),
                                record("Rava.Bytes.TruncatedUtf8", &[("pending", "Nat")]),
                                variant("Rava.Bytes.Utf8ChunkIssue", &[("MalformedUtf8", Some("Rava.Bytes.MalformedUtf8Chunk"))]),
                                record("Rava.Bytes.Utf8Decoder", &[("pending", "Bytes")]),
                                variant("Rava.Bytes.Utf8EndIssue", &[("Truncated", Some("Rava.Bytes.TruncatedUtf8"))]),
                            ],
                        },
                        {
                            "module": "Rava.Codec",
                            "operations": [
                                op!(136, "Codec", "integral number", ["value" => "Number"], "Option<Int>"),
                                op!(137, "Codec", "check tree limits", ["value" => "DataTree", "within" => "Rava.Codec.TreeLimits"], "Outcome<Unit,Rava.Failure.Failure<Rava.Codec.FieldIssue,Rava.Codec.CodecContext>>"),
                            ],
                            "types": [
                                record("Rava.Codec.CodecContext", &[("path", "List<Rava.Codec.CodecPathSegment>")]),
                                variant("Rava.Codec.CodecPathSegment", &[("Field", Some("String")), ("Element", Some("Index"))]),
                                variant("Rava.Codec.FieldIssue", &[
                                    ("Required", None), ("NullDisallowed", None), ("UnknownField", None),
                                    ("WrongKind", Some("Rava.Codec.NodeMismatch")),
                                    ("DuplicateFields", Some("DuplicateKey<String>")),
                                    ("FractionalNumber", None), ("NegativeNumber", None),
                                    ("LimitExceeded", Some("Rava.Codec.TreeLimit")),
                                ]),
                                variant("Rava.Codec.NodeKind", &[
                                    ("Null", None), ("Boolean", None), ("Number", None),
                                    ("String", None), ("List", None), ("Object", None),
                                ]),
                                record("Rava.Codec.NodeMismatch", &[("expected", "Rava.Codec.NodeKind"), ("actual", "Rava.Codec.NodeKind")]),
                                record("Rava.Codec.TreeLimit", &[("kind", "Rava.Codec.TreeLimitKind"), ("maximum", "Nat"), ("observed", "Nat")]),
                                variant("Rava.Codec.TreeLimitKind", &[("Nodes", None), ("Depth", None), ("StringBytes", None), ("NumberBits", None)]),
                                record("Rava.Codec.TreeLimits", &[
                                    ("maximum_nodes", "Nat"), ("maximum_depth", "Nat"),
                                    ("maximum_string_bytes", "Nat"), ("maximum_number_bits", "Nat"),
                                ]),
                            ],
                        },
                        {
                            "module": "Rava.Environment",
                            "operations": [
                                requiring(op!(142, "Environment", "environment value", ["named" => "String", "using" => "Rava.Environment.EnvironmentGrant"], "Outcome<Option<String>,Rava.Environment.EnvironmentIssue>"), &["Environment"]),
                                requiring(op!(387, "Environment", "narrow environment", ["to" => "List<String>", "from" => "Rava.Environment.EnvironmentGrant"], "Outcome<Rava.Environment.EnvironmentGrant,Rava.Environment.EnvironmentIssue>"), &["Environment"]),
                            ],
                            "types": [
                                {"kind": "opaque", "name": "Rava.Environment.EnvironmentGrant", "binding": "KernelEnvironmentGrant"},
                                variant("Rava.Environment.EnvironmentIssue", &[("Denied", None), ("InvalidName", None), ("InvalidEncoding", None)]),
                            ],
                        },
                        {
                            "module": "Rava.Failure",
                            "operations": [],
                            "types": [
                                record("Rava.Failure.Failure<Rava.Codec.FieldIssue,Rava.Codec.CodecContext>", &[
                                    ("reason", "Rava.Codec.FieldIssue"), ("context", "Rava.Codec.CodecContext"),
                                ]),
                                record("Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>", &[
                                    ("reason", "Rava.Database.DatabaseIssue"), ("context", "Rava.Database.DatabaseContext"),
                                ]),
                                record("Rava.Failure.Failure<Rava.Database.MigrationIssue,Rava.Database.MigrationContext>", &[
                                    ("reason", "Rava.Database.MigrationIssue"), ("context", "Rava.Database.MigrationContext"),
                                ]),
                                record("Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>", &[
                                    ("reason", "Rava.Database.RowIssue"), ("context", "Rava.Database.RowContext"),
                                ]),
                                record("Rava.Failure.Failure<Rava.HttpClient.ExchangeIssue,Rava.HttpClient.Exchange>", &[("reason", "Rava.HttpClient.ExchangeIssue"), ("context", "Rava.HttpClient.Exchange")]),
                                record("Rava.Failure.Failure<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpContext>", &[
                                    ("reason", "Rava.HttpClient.HttpIssue"), ("context", "Rava.HttpClient.HttpContext"),
                                ]),
                                record("Rava.Failure.Origin", &[("source", "String"), ("line", "Nat"), ("column", "Nat")]),
                            ],
                        },
                        {
                            "module": "Rava.IO",
                            "operations": [
                                requiring(op!(143, "IO", "deadline after", ["duration" => "Duration", "using" => "Clock"], "Outcome<Rava.IO.Deadline,Rava.IO.DeadlineIssue>"), &["Clock"]),
                                requiring(op!(149, "IO", "read bytes", ["from" => "Rava.IO.Reader<R,C>", "maximum" => "Nat", "wait" => "Rava.IO.Wait"], "Outcome<Option<Bytes>,Rava.IO.ReadFailure<R>>"), &["FileRead", "Network", "Console", "State"]),
                                requiring(op!(150, "IO", "write bytes", ["content" => "Bytes", "to" => "Rava.IO.Writer<W,F,C>", "wait" => "Rava.IO.Wait"], "Outcome<Rava.IO.WriteProgress,Rava.IO.WriteFailure<W>>"), &["FileWrite", "Network", "Console", "State"]),
                                requiring(op!(151, "IO", "flush writer", ["writer" => "Rava.IO.Writer<W,F,C>", "wait" => "Rava.IO.Wait"], "Outcome<F,Rava.IO.FlushFailure<W,F>>"), &["FileWrite", "Network", "Console", "State"]),
                                requiring(op!(152, "IO", "close reader", ["reader" => "Rava.IO.Reader<R,C>"], "Outcome<Unit,Rava.IO.CloseFailure<C>>"), &["FileRead", "Network", "Console", "State"]),
                                requiring(op!(153, "IO", "close writer", ["writer" => "Rava.IO.Writer<W,F,C>"], "Outcome<Unit,Rava.IO.CloseFailure<C>>"), &["FileWrite", "Network", "Console", "State"]),
                                requiring(op!(154, "IO", "close connection", ["connection" => "Rava.IO.Connection<R,W,F,C>"], "Rava.IO.ConnectionClose<C>"), &["FileRead", "FileWrite", "Network", "Console", "State"]),
                            ],
                            "types": [
                                record("Rava.IO.CloseFailure<C>", &[("reason", "C")]),
                                record("Rava.IO.Connection<R,W,F,C>", &[("input", "Rava.IO.Reader<R,C>"), ("output", "Rava.IO.Writer<W,F,C>")]),
                                record("Rava.IO.ConnectionClose<C>", &[("input", "Outcome<Unit,Rava.IO.CloseFailure<C>>"), ("output", "Outcome<Unit,Rava.IO.CloseFailure<C>>")]),
                                {"kind": "opaque", "name": "Rava.IO.Deadline", "binding": "KernelDeadline"},
                                variant("Rava.IO.DeadlineIssue", &[("Denied", None), ("Unavailable", None), ("OutOfRange", None)]),
                                record("Rava.IO.FlushFailure<W,F>", &[("reason", "Rava.IO.IOStop<W>"), ("completed", "Option<F>")]),
                                variant("Rava.IO.IOStop<E>", &[("Domain", Some("E")), ("WouldBlock", None), ("DeadlineExceeded", None), ("Cancelled", None), ("Denied", None), ("Closed", None), ("InvalidLimit", None), ("UnsupportedWait", None)]),
                                record("Rava.IO.ReadFailure<R>", &[("reason", "Rava.IO.IOStop<R>"), ("content", "Bytes")]),
                                record("Rava.IO.Reader<R,C>", &[("handle", "Int")]),
                                variant("Rava.IO.Wait", &[("Immediate", None), ("For", Some("Duration")), ("Until", Some("Rava.IO.Deadline")), ("Unbounded", None)]),
                                record("Rava.IO.WriteFailure<W>", &[("reason", "Rava.IO.IOStop<W>"), ("progress", "Rava.IO.WriteProgress")]),
                                record("Rava.IO.WriteProgress", &[("accepted", "Nat"), ("uncertain", "Nat")]),
                                record("Rava.IO.Writer<W,F,C>", &[("handle", "Int")]),
                            ],
                        },
                        {
                            "module": "Rava.Json",
                            "operations": [
                                op!(138, "Json", "json tree", ["from" => "Json"], "DataTree"),
                                op!(139, "Json", "make json", ["from" => "DataTree"], "Json"),
                            ],
                            "types": [],
                        },
                        {
                            "module": "Rava.List",
                            "operations": [
                                op!(236, "List", "prepend", ["value" => "T", "to" => "List<T>"], "List<T>"),
                                op!(237, "List", "reverse", ["in" => "List<T>"], "List<T>"),
                            ],
                            "types": [],
                        },
                        {
                            "module": "Rava.Mathematics",
                            "operations": [
                                op!(238, "Mathematics", "divide integers", ["dividend" => "Int", "divisor" => "Int", "policy" => "Rava.Mathematics.DivisionPolicy"], "Outcome<Rava.Mathematics.IntegerDivision,ArithmeticIssue>"),
                                op!(239, "Mathematics", "greatest common divisor", ["of" => "Int", "and" => "Int"], "Nat"),
                                op!(240, "Mathematics", "least common multiple", ["of" => "Int", "and" => "Int"], "Nat"),
                                op!(241, "Mathematics", "integer power", ["base" => "Int", "exponent" => "Nat"], "Int"),
                                op!(242, "Mathematics", "integer square root", ["of" => "Nat"], "Nat"),
                                op!(243, "Mathematics", "numerator", ["of" => "Number"], "Int"),
                                op!(244, "Mathematics", "denominator", ["of" => "Number"], "Nat"),
                                op!(245, "Mathematics", "number power", ["base" => "Number", "exponent" => "Int"], "Outcome<Number,ArithmeticIssue>"),
                                op!(246, "Mathematics", "round to integer", ["value" => "Number", "mode" => "RoundingMode"], "Int"),
                                op!(247, "Mathematics", "approximate subtract", ["of" => "Float64", "minus" => "Float64"], "Float64"),
                                op!(248, "Mathematics", "approximate multiply", ["left" => "Float64", "right" => "Float64"], "Float64"),
                                op!(249, "Mathematics", "approximate divide", ["dividend" => "Float64", "divisor" => "Float64"], "Float64"),
                                op!(250, "Mathematics", "approximate negate", ["of" => "Float64"], "Float64"),
                                op!(251, "Mathematics", "approximate absolute", ["of" => "Float64"], "Float64"),
                                op!(252, "Mathematics", "approximate compare", ["left" => "Float64", "right" => "Float64"], "Option<Rava.Mathematics.Comparison>"),
                                op!(253, "Mathematics", "exact number", ["value" => "Float64"], "Outcome<Number,Rava.Mathematics.NonFiniteIssue>"),
                                op!(254, "Mathematics", "approximate square root", ["of" => "Float64"], "Float64"),
                                op!(255, "Mathematics", "approximate cube root", ["of" => "Float64"], "Float64"),
                                op!(256, "Mathematics", "approximate exponential", ["of" => "Float64"], "Float64"),
                                op!(257, "Mathematics", "approximate natural logarithm", ["of" => "Float64"], "Float64"),
                                op!(258, "Mathematics", "approximate binary logarithm", ["of" => "Float64"], "Float64"),
                                op!(259, "Mathematics", "approximate decimal logarithm", ["of" => "Float64"], "Float64"),
                                op!(260, "Mathematics", "approximate power", ["base" => "Float64", "exponent" => "Float64"], "Float64"),
                                op!(261, "Mathematics", "approximate sine", ["of" => "Float64"], "Float64"),
                                op!(262, "Mathematics", "approximate cosine", ["of" => "Float64"], "Float64"),
                                op!(263, "Mathematics", "approximate tangent", ["of" => "Float64"], "Float64"),
                                op!(264, "Mathematics", "approximate arc sine", ["of" => "Float64"], "Float64"),
                                op!(265, "Mathematics", "approximate arc cosine", ["of" => "Float64"], "Float64"),
                                op!(266, "Mathematics", "approximate arc tangent", ["of" => "Float64"], "Float64"),
                                op!(267, "Mathematics", "approximate arc tangent of ratio", ["numerator" => "Float64", "denominator" => "Float64"], "Float64"),
                                op!(268, "Mathematics", "approximate hypotenuse", ["of" => "Float64", "and" => "Float64"], "Float64"),
                                op!(269, "Mathematics", "approximate pi", [], "Float64"),
                                op!(270, "Mathematics", "approximate euler number", [], "Float64"),
                            ],
                            "types": [
                                variant("Rava.Mathematics.Comparison", &[("Less", None), ("Equal", None), ("Greater", None)]),
                                variant("Rava.Mathematics.DivisionPolicy", &[("TowardZero", None), ("Floor", None), ("NonNegativeRemainder", None)]),
                                record("Rava.Mathematics.IntegerDivision", &[("quotient", "Int"), ("remainder", "Int")]),
                                variant("Rava.Mathematics.NonFiniteIssue", &[("NotANumber", None), ("PositiveInfinity", None), ("NegativeInfinity", None)]),
                            ],
                        },
                    { "module": "Rava.Pattern", "operations": [
        op!(287, "Pattern", "compile pattern", ["from" => "String"], "Outcome<Rava.Pattern.Pattern,Rava.Pattern.PatternIssue>"),
        op!(288, "Pattern", "pattern source", ["of" => "Rava.Pattern.Pattern"], "String"),
        op!(289, "Pattern", "group names", ["of" => "Rava.Pattern.Pattern"], "List<Option<String>>"),
        op!(290, "Pattern", "has match", ["in" => "String", "using" => "Rava.Pattern.Pattern"], "Bool"),
        op!(291, "Pattern", "first match", ["in" => "String", "using" => "Rava.Pattern.Pattern", "starting" => "Index"], "Outcome<Option<Rava.Pattern.Match>,Rava.String.StringSearchIssue>"),
        op!(292, "Pattern", "all matches", ["in" => "String", "using" => "Rava.Pattern.Pattern"], "List<Rava.Pattern.Match>"),
        op!(293, "Pattern", "split by pattern", ["of" => "String", "using" => "Rava.Pattern.Pattern"], "List<String>"),
        op!(294, "Pattern", "replacement", ["for" => "Rava.Pattern.Pattern", "template" => "String"], "Outcome<Rava.Pattern.Replacement,Rava.Pattern.ReplacementIssue>"),
        op!(295, "Pattern", "replacement pattern", ["of" => "Rava.Pattern.Replacement"], "Rava.Pattern.Pattern"),
        op!(296, "Pattern", "replacement template", ["of" => "Rava.Pattern.Replacement"], "String"),
        op!(297, "Pattern", "replace all matches", ["in" => "String", "using" => "Rava.Pattern.Replacement"], "String"),
        op!(298, "Pattern", "replace first match", ["in" => "String", "using" => "Rava.Pattern.Replacement"], "String"),
        op!(299, "Pattern", "splice matches", ["in" => "String", "using" => "Rava.Pattern.Pattern", "with" => "List<String>"], "String")
        ], "types": [
        record("Rava.Pattern.BoundExceeded", &[("bound", "Rava.Pattern.ProgramBound"), ("maximum", "Nat")]),
        record("Rava.Pattern.Capture", &[("range", "Rava.String.ScalarRange"), ("text", "String")]),
        record("Rava.Pattern.GroupsExceeded", &[("maximum", "Nat"), ("at", "Index")]),
        record("Rava.Pattern.MalformedPattern", &[("part", "Rava.Pattern.PatternPart"), ("range", "Rava.String.ScalarRange")]),
        record("Rava.Pattern.Match", &[("range", "Rava.String.ScalarRange"), ("text", "String"), ("groups", "List<Option<Rava.Pattern.Capture>>"), ("named", "Dictionary<String,Option<Rava.Pattern.Capture>>")]),
        record("Rava.Pattern.NestingExceeded", &[("maximum", "Nat"), ("at", "Index")]),
        {"kind": "opaque", "name": "Rava.Pattern.Pattern", "binding": "KernelPattern"},
        variant("Rava.Pattern.PatternIssue", &[("Unsupported", Some("Rava.Pattern.UnsupportedPattern")), ("Malformed", Some("Rava.Pattern.MalformedPattern")), ("TooDeep", Some("Rava.Pattern.NestingExceeded")), ("TooManyGroups", Some("Rava.Pattern.GroupsExceeded")), ("TooLong", Some("Rava.Pattern.SourceLimit")), ("TooLarge", Some("Rava.Pattern.BoundExceeded"))]),
        variant("Rava.Pattern.PatternPart", &[("Escape", None), ("Class", None), ("Property", None), ("Group", None), ("GroupName", None), ("Repetition", None), ("Flags", None), ("WordBoundary", None)]),
        variant("Rava.Pattern.ProgramBound", &[("ProgramBytes", None), ("CaptureStates", None), ("UnicodeClasses", None)]),
        {"kind": "opaque", "name": "Rava.Pattern.Replacement", "binding": "KernelReplacement"},
        variant("Rava.Pattern.ReplacementIssue", &[("UnknownGroup", Some("Rava.String.ScalarRange")), ("InvalidHole", Some("Rava.String.ScalarRange")), ("UnclosedHole", Some("Rava.String.ScalarRange")), ("StrayDollar", Some("Rava.String.ScalarRange"))]),
        record("Rava.Pattern.SourceLimit", &[("requested", "Nat"), ("maximum", "Nat")]),
        variant("Rava.Pattern.UnsupportedConstruct", &[("Backreference", None), ("Lookaround", None), ("ByteMode", None), ("LineEndingFlag", None)]),
        record("Rava.Pattern.UnsupportedPattern", &[("construct", "Rava.Pattern.UnsupportedConstruct"), ("range", "Rava.String.ScalarRange")])
        ]},
                { "module": "Rava.Url", "operations": [
    op!(300, "Url", "parse url", ["from" => "String"], "Outcome<Rava.Url.Url,Rava.Url.ParseUrlIssue>"),
    op!(301, "Url", "resolve url", ["reference" => "String", "against" => "Rava.Url.Url"], "Outcome<Rava.Url.Url,Rava.Url.ResolveUrlIssue>"),
    op!(302, "Url", "render url", ["value" => "Rava.Url.Url"], "String"),
    op!(303, "Url", "components", ["of" => "Rava.Url.Url"], "Rava.Url.UrlComponents"),
    op!(304, "Url", "append path segment", ["to" => "Rava.Url.Url", "segment" => "String"], "Outcome<Rava.Url.Url,Rava.Url.SegmentIssue>"),
    op!(305, "Url", "append query parameter", ["to" => "Rava.Url.Url", "name" => "String", "value" => "String"], "Rava.Url.Url"),
    op!(306, "Url", "replace query parameters", ["in" => "Rava.Url.Url", "with" => "List<Pair<String,String>>"], "Rava.Url.Url"),
    op!(307, "Url", "replace fragment", ["in" => "Rava.Url.Url", "with" => "Option<String>"], "Rava.Url.Url"),
    op!(308, "Url", "normalized url", ["of" => "Rava.Url.Url"], "Rava.Url.Url"),
    op!(309, "Url", "percent encode", ["from" => "Bytes", "set" => "Rava.Url.EncodeSet"], "String"),
    op!(310, "Url", "percent decode", ["from" => "String"], "Outcome<Bytes,Rava.Url.PercentIssue>"),
    op!(311, "Url", "percent decode string", ["from" => "String"], "Outcome<String,Rava.Url.EscapedTextIssue>"),
    op!(312, "Url", "encode form", ["from" => "List<Pair<String,String>>"], "String"),
    op!(313, "Url", "decode form", ["from" => "String"], "Outcome<List<Pair<String,String>>,Rava.Url.EscapedTextIssue>"),
    op!(314, "Url", "query parameters", ["of" => "Rava.Url.Url"], "Outcome<List<Pair<String,String>>,Rava.Url.QueryIssue>")
    ], "types": [
    variant("Rava.Url.EncodeSet", &[("Component", None), ("Path", None), ("Query", None), ("Fragment", None)]),
    variant("Rava.Url.EscapedTextIssue", &[("MalformedEscape", Some("Rava.String.UnexpectedScalar")), ("MalformedUtf8", Some("Rava.String.UnexpectedScalar"))]),
    variant("Rava.Url.Host", &[("Domain", Some("String")), ("Ipv4", Some("String")), ("Ipv6", Some("String")), ("Opaque", Some("String"))]),
    variant("Rava.Url.ParseUrlIssue", &[("Invalid", Some("Rava.Url.UrlIssue")), ("RelativeReference", None)]),
    variant("Rava.Url.PercentIssue", &[("MalformedEscape", Some("Rava.String.UnexpectedScalar"))]),
    variant("Rava.Url.QueryIssue", &[("MalformedUtf8", Some("Rava.String.UnexpectedScalar"))]),
    variant("Rava.Url.ResolveUrlIssue", &[("Invalid", Some("Rava.Url.UrlIssue")), ("OpaqueBase", None)]),
    variant("Rava.Url.SegmentIssue", &[("DotSegment", None), ("OpaquePath", None)]),
    {"kind": "opaque", "name": "Rava.Url.Url", "binding": "KernelUrl"},
    record("Rava.Url.UrlComponents", &[("scheme", "String"), ("host", "Option<Rava.Url.Host>"), ("port", "Option<Nat>"), ("path", "String"), ("segments", "Option<List<String>>"), ("query", "Option<String>"), ("fragment", "Option<String>")]),
    variant("Rava.Url.UrlIssue", &[("InvalidScalar", Some("Rava.String.UnexpectedScalar")), ("MalformedEscape", Some("Rava.String.UnexpectedScalar")), ("ExpectedAuthority", None), ("EmptyHost", None), ("HostTooLong", None), ("InvalidHost", None), ("InvalidIpv4", None), ("InvalidIpv6", None), ("InvalidPort", None), ("EmbeddedCredentials", None), ("UnsupportedScheme", None)])
    ]},
                {"module":"Rava.Time","operations":[{"code":358,"name":"start stopwatch","intrinsic":"_rava_time_start_stopwatch","parameters":[{"label":"using","type":"Clock"}],"result":"Outcome<Rava.Time.Stopwatch,Rava.Time.TimerIssue>","effects":["Clock"]},{"code":359,"name":"elapsed time","intrinsic":"_rava_time_elapsed_time","parameters":[{"label":"of","type":"Rava.Time.Stopwatch"},{"label":"using","type":"Clock"}],"result":"Outcome<Duration,Rava.Time.TimerIssue>","effects":["Clock"]},{"code":360,"name":"wait","intrinsic":"_rava_time_wait","parameters":[{"label":"for","type":"Duration"},{"label":"using","type":"Clock"}],"result":"Outcome<Unit,Rava.Time.TimerIssue>","effects":["Clock"]},{"code":361,"name":"wait until","intrinsic":"_rava_time_wait_until","parameters":[{"label":"deadline","type":"Rava.IO.Deadline"},{"label":"using","type":"Clock"}],"result":"Outcome<Unit,Rava.Time.TimerIssue>","effects":["Clock"]},{"code":362,"name":"start schedule","intrinsic":"_rava_time_start_schedule","parameters":[{"label":"every","type":"Duration"},{"label":"missed","type":"Rava.Time.MissedTicks"},{"label":"using","type":"Clock"}],"result":"Outcome<Rava.Time.Schedule,Rava.Time.TimerIssue>","effects":["Clock"]},{"code":363,"name":"wait for next tick","intrinsic":"_rava_time_wait_for_next_tick","parameters":[{"label":"of","type":"Rava.Time.Schedule"},{"label":"using","type":"Clock"}],"result":"Outcome<Rava.Time.Tick,Rava.Time.TimerIssue>","effects":["Clock"]},{"code":364,"name":"calendar context","intrinsic":"_rava_time_calendar_context","parameters":[{"label":"zone","type":"String"},{"label":"gap","type":"GapPolicy"},{"label":"overlap","type":"OverlapPolicy"},{"label":"month_end","type":"MonthEndPolicy"}],"result":"Outcome<CalendarContext,CalendarIssue>","effects":[]},{"code":365,"name":"as civil time","intrinsic":"_rava_time_as_civil_time","parameters":[{"label":"value","type":"Instant"},{"label":"using","type":"CalendarContext"}],"result":"Outcome<CivilTime,CalendarIssue>","effects":[]},{"code":366,"name":"as instant","intrinsic":"_rava_time_as_instant","parameters":[{"label":"value","type":"CivilTime"},{"label":"using","type":"CalendarContext"}],"result":"Outcome<Instant,CalendarIssue>","effects":[]},{"code":367,"name":"civil date","intrinsic":"_rava_time_civil_date","parameters":[{"label":"value","type":"String"}],"result":"Outcome<Rava.Time.CivilDate,CalendarIssue>","effects":[]},{"code":368,"name":"make civil date","intrinsic":"_rava_time_make_civil_date","parameters":[{"label":"year","type":"Int"},{"label":"month","type":"Nat"},{"label":"day","type":"Nat"}],"result":"Outcome<Rava.Time.CivilDate,CalendarIssue>","effects":[]},{"code":369,"name":"date part","intrinsic":"_rava_time_date_part","parameters":[{"label":"of","type":"CivilTime"}],"result":"Rava.Time.CivilDate","effects":[]},{"code":370,"name":"civil parts","intrinsic":"_rava_time_civil_parts","parameters":[{"label":"of","type":"CivilTime"}],"result":"Rava.Time.CivilParts","effects":[]},{"code":371,"name":"date parts","intrinsic":"_rava_time_date_parts","parameters":[{"label":"of","type":"Rava.Time.CivilDate"}],"result":"Rava.Time.DateParts","effects":[]},{"code":372,"name":"weekday","intrinsic":"_rava_time_weekday","parameters":[{"label":"of","type":"Rava.Time.CivilDate"}],"result":"Rava.Time.Weekday","effects":[]},{"code":373,"name":"days between","intrinsic":"_rava_time_days_between","parameters":[{"label":"from","type":"Rava.Time.CivilDate"},{"label":"to","type":"Rava.Time.CivilDate"}],"result":"Int","effects":[]},{"code":374,"name":"advance date","intrinsic":"_rava_time_advance_date","parameters":[{"label":"from","type":"Rava.Time.CivilDate"},{"label":"months","type":"Int"},{"label":"days","type":"Int"},{"label":"month_end","type":"MonthEndPolicy"}],"result":"Outcome<Rava.Time.CivilDate,CalendarIssue>","effects":[]},{"code":375,"name":"render instant","intrinsic":"_rava_time_render_instant","parameters":[{"label":"value","type":"Instant"}],"result":"Outcome<String,Rava.Time.TimeTextIssue>","effects":[]},{"code":376,"name":"parse instant","intrinsic":"_rava_time_parse_instant","parameters":[{"label":"from","type":"String"}],"result":"Outcome<Instant,Rava.Time.TimeTextIssue>","effects":[]},{"code":377,"name":"render civil time","intrinsic":"_rava_time_render_civil_time","parameters":[{"label":"value","type":"CivilTime"}],"result":"String","effects":[]},{"code":378,"name":"render civil date","intrinsic":"_rava_time_render_civil_date","parameters":[{"label":"value","type":"Rava.Time.CivilDate"}],"result":"String","effects":[]},{"code":379,"name":"render duration","intrinsic":"_rava_time_render_duration","parameters":[{"label":"value","type":"Duration"}],"result":"String","effects":[]},{"code":380,"name":"parse duration","intrinsic":"_rava_time_parse_duration","parameters":[{"label":"from","type":"String"}],"result":"Outcome<Duration,Rava.Time.TimeTextIssue>","effects":[]}],"types":[{"kind":"record","name":"Rava.Time.CivilDate","fields":[{"name":"ordinal","type":"Int"}]},{"kind":"record","name":"Rava.Time.CivilParts","fields":[{"name":"year","type":"Int"},{"name":"month","type":"Nat"},{"name":"day","type":"Nat"},{"name":"hour","type":"Nat"},{"name":"minute","type":"Nat"},{"name":"second","type":"Nat"},{"name":"nanosecond","type":"Nat"}]},{"kind":"record","name":"Rava.Time.DateParts","fields":[{"name":"year","type":"Int"},{"name":"month","type":"Nat"},{"name":"day","type":"Nat"}]},{"kind":"variant","name":"Rava.Time.MissedTicks","cases":[{"name":"Skip","payload":null},{"name":"Burst","payload":null}]},{"kind":"record","name":"Rava.Time.Schedule","fields":[{"name":"domain","type":"Int"},{"name":"next","type":"Int"},{"name":"interval","type":"Int"},{"name":"missed","type":"Rava.Time.MissedTicks"}]},{"kind":"record","name":"Rava.Time.Stopwatch","fields":[{"name":"domain","type":"Int"},{"name":"instant","type":"Int"}]},{"kind":"record","name":"Rava.Time.Tick","fields":[{"name":"schedule","type":"Rava.Time.Schedule"},{"name":"missed","type":"Nat"}]},{"kind":"variant","name":"Rava.Time.TimeTextIssue","cases":[{"name":"Unexpected","payload":"Rava.String.UnexpectedScalar"},{"name":"LeapSecond","payload":null},{"name":"OutOfRange","payload":null}]},{"kind":"variant","name":"Rava.Time.TimerIssue","cases":[{"name":"Denied","payload":null},{"name":"Unavailable","payload":null},{"name":"Cancelled","payload":null},{"name":"InvalidLimit","payload":null}]},{"kind":"variant","name":"Rava.Time.Weekday","cases":[{"name":"Monday","payload":null},{"name":"Tuesday","payload":null},{"name":"Wednesday","payload":null},{"name":"Thursday","payload":null},{"name":"Friday","payload":null},{"name":"Saturday","payload":null},{"name":"Sunday","payload":null}]}]},
                    {"module":"Rava.Console","operations":[{"code":352,"name":"standard input","intrinsic":"_rava_console_standard_input","parameters":[{"label":"using","type":"Console"}],"result":"Outcome<Rava.IO.Reader<Rava.Console.ConsoleIssue,Rava.Console.ConsoleIssue>,Rava.Console.ConsoleIssue>","effects":["Console"]},{"code":353,"name":"standard output","intrinsic":"_rava_console_standard_output","parameters":[{"label":"using","type":"Console"}],"result":"Outcome<Rava.IO.Writer<Rava.Console.ConsoleIssue,Rava.Console.ConsoleReceipt,Rava.Console.ConsoleIssue>,Rava.Console.ConsoleIssue>","effects":["Console"]},{"code":354,"name":"standard error","intrinsic":"_rava_console_standard_error","parameters":[{"label":"using","type":"Console"}],"result":"Outcome<Rava.IO.Writer<Rava.Console.ConsoleIssue,Rava.Console.ConsoleReceipt,Rava.Console.ConsoleIssue>,Rava.Console.ConsoleIssue>","effects":["Console"]},{"code":355,"name":"terminal info","intrinsic":"_rava_console_terminal_info","parameters":[{"label":"channel","type":"Rava.Console.Channel"},{"label":"using","type":"Console"}],"result":"Outcome<Rava.Console.TerminalInfo,Rava.Console.ConsoleIssue>","effects":["Console"]},{"code":356,"name":"render line","intrinsic":"_rava_console_render_line","parameters":[{"label":"value","type":"String"},{"label":"style","type":"Rava.Console.Style"},{"label":"presentation","type":"Rava.Console.Presentation"},{"label":"profile","type":"Rava.Console.TerminalProfile"}],"result":"Rava.Console.RenderedLine","effects":[]},{"code":357,"name":"exit status","intrinsic":"_rava_console_exit_status","parameters":[{"label":"code","type":"Nat"}],"result":"Outcome<Rava.Console.ExitStatus,Rava.Console.ConsoleIssue>","effects":[]},{"code":388,"effects":["Console"],"intrinsic":"_rava_console_limit_console","name":"limit console","parameters":[{"label":"to","type":"Nat"},{"label":"from","type":"Console"}],"result":"Outcome<Console,Rava.Console.ConsoleIssue>"},{"code":389,"effects":["Console"],"intrinsic":"_rava_console_read_from_console","name":"read from console","parameters":[{"label":"from","type":"Rava.IO.Reader<Rava.Console.ConsoleIssue,Rava.Console.ConsoleIssue>"},{"label":"maximum","type":"Nat"},{"label":"wait","type":"Rava.IO.Wait"}],"result":"Outcome<Option<Bytes>,Rava.IO.ReadFailure<Rava.Console.ConsoleIssue>>"},{"code":390,"effects":["Console"],"intrinsic":"_rava_console_write_to_console","name":"write to console","parameters":[{"label":"content","type":"Bytes"},{"label":"to","type":"Rava.IO.Writer<Rava.Console.ConsoleIssue,Rava.Console.ConsoleReceipt,Rava.Console.ConsoleIssue>"},{"label":"wait","type":"Rava.IO.Wait"}],"result":"Outcome<Rava.IO.WriteProgress,Rava.IO.WriteFailure<Rava.Console.ConsoleIssue>>"},{"code":391,"effects":["Console"],"intrinsic":"_rava_console_flush_console_writer","name":"flush console writer","parameters":[{"label":"writer","type":"Rava.IO.Writer<Rava.Console.ConsoleIssue,Rava.Console.ConsoleReceipt,Rava.Console.ConsoleIssue>"},{"label":"wait","type":"Rava.IO.Wait"}],"result":"Outcome<Rava.Console.ConsoleReceipt,Rava.IO.FlushFailure<Rava.Console.ConsoleIssue,Rava.Console.ConsoleReceipt>>"},{"code":392,"effects":["Console"],"intrinsic":"_rava_console_close_console_reader","name":"close console reader","parameters":[{"label":"reader","type":"Rava.IO.Reader<Rava.Console.ConsoleIssue,Rava.Console.ConsoleIssue>"}],"result":"Outcome<Unit,Rava.IO.CloseFailure<Rava.Console.ConsoleIssue>>"},{"code":393,"effects":["Console"],"intrinsic":"_rava_console_close_console_writer","name":"close console writer","parameters":[{"label":"writer","type":"Rava.IO.Writer<Rava.Console.ConsoleIssue,Rava.Console.ConsoleReceipt,Rava.Console.ConsoleIssue>"}],"result":"Outcome<Unit,Rava.IO.CloseFailure<Rava.Console.ConsoleIssue>>"}],"types":[{"kind":"variant","name":"Rava.Console.Channel","cases":[{"name":"Input","payload":null},{"name":"Output","payload":null},{"name":"Error","payload":null}]},{"kind":"variant","name":"Rava.Console.ColorPolicy","cases":[{"name":"Never","payload":null},{"name":"WhenTerminal","payload":null},{"name":"Always","payload":null}]},{"kind":"variant","name":"Rava.Console.ConsoleIssue","cases":[{"name":"Denied","payload":null},{"name":"Busy","payload":null},{"name":"Unavailable","payload":null},{"name":"BrokenPipe","payload":null},{"name":"TooLarge","payload":null},{"name":"Other","payload":"SafeDiagnostic"},{"name":"InvalidExitCode","payload":null}]},{"kind":"record","name":"Rava.Console.ConsoleReceipt","fields":[{"name":"accepted","type":"Nat"}]},{"kind":"record","name":"Rava.Console.ExitStatus","fields":[{"name":"code","type":"Nat"}]},{"kind":"variant","name":"Rava.Console.Presentation","cases":[{"name":"Plain","payload":null},{"name":"Ansi","payload":null}]},{"kind":"record","name":"Rava.Console.RenderedLine","fields":[{"name":"text","type":"String"},{"name":"columns","type":"Nat"}]},{"kind":"variant","name":"Rava.Console.Style","cases":[{"name":"Plain","payload":null},{"name":"Emphasis","payload":null},{"name":"Success","payload":null},{"name":"Warning","payload":null},{"name":"Failure","payload":null}]},{"kind":"record","name":"Rava.Console.TerminalInfo","fields":[{"name":"terminal","type":"Bool"},{"name":"columns","type":"Option<Nat>"}]},{"kind":"variant","name":"Rava.Console.TerminalProfile","cases":[{"name":"Unicode17Narrow","payload":null}]}]},
                    {"module":"Rava.Files","operations":[{"code":328,"name":"root path","intrinsic":"_rava_files_root_path","parameters":[],"result":"RelativePath","effects":[]},{"code":329,"name":"child path","intrinsic":"_rava_files_child_path","parameters":[{"label":"of","type":"RelativePath"},{"label":"name","type":"String"}],"result":"Outcome<RelativePath,PathIssue>","effects":[]},{"code":330,"name":"parent path","intrinsic":"_rava_files_parent_path","parameters":[{"label":"of","type":"RelativePath"}],"result":"Option<RelativePath>","effects":[]},{"code":331,"name":"file name","intrinsic":"_rava_files_file_name","parameters":[{"label":"of","type":"RelativePath"}],"result":"Option<String>","effects":[]},{"code":332,"name":"path segments","intrinsic":"_rava_files_path_segments","parameters":[{"label":"of","type":"RelativePath"}],"result":"List<String>","effects":[]},{"code":333,"name":"render path","intrinsic":"_rava_files_render_path","parameters":[{"label":"value","type":"RelativePath"}],"result":"String","effects":[]},{"code":334,"name":"narrow file read","intrinsic":"_rava_files_narrow_file_read","parameters":[{"label":"to","type":"RelativePath"},{"label":"from","type":"FileRead"}],"result":"Outcome<FileRead,Rava.Files.FilesIssue>","effects":["FileRead"]},{"code":335,"name":"narrow file write","intrinsic":"_rava_files_narrow_file_write","parameters":[{"label":"to","type":"RelativePath"},{"label":"from","type":"FileWrite"}],"result":"Outcome<FileWrite,Rava.Files.FilesIssue>","effects":["FileWrite"]},{"code":336,"name":"list directory","intrinsic":"_rava_files_list_directory","parameters":[{"label":"at","type":"RelativePath"},{"label":"using","type":"FileRead"}],"result":"Outcome<List<Rava.Files.DirectoryEntry>,Rava.Files.FilesIssue>","effects":["FileRead"]},{"code":337,"name":"walk directory","intrinsic":"_rava_files_walk_directory","parameters":[{"label":"at","type":"RelativePath"},{"label":"depth","type":"Nat"},{"label":"using","type":"FileRead"}],"result":"Outcome<List<Rava.Files.WalkEntry>,Rava.Files.FilesIssue>","effects":["FileRead"]},{"code":338,"name":"file info","intrinsic":"_rava_files_file_info","parameters":[{"label":"at","type":"RelativePath"},{"label":"using","type":"FileRead"}],"result":"Outcome<Rava.Files.FileInfo,Rava.Files.FilesIssue>","effects":["FileRead"]},{"code":339,"name":"directory snapshot","intrinsic":"_rava_files_directory_snapshot","parameters":[{"label":"at","type":"RelativePath"},{"label":"depth","type":"Nat"},{"label":"using","type":"FileRead"}],"result":"Outcome<Rava.Files.DirectorySnapshot,Rava.Files.FilesIssue>","effects":["FileRead"]},{"code":340,"name":"snapshot changes","intrinsic":"_rava_files_snapshot_changes","parameters":[{"label":"from","type":"Rava.Files.DirectorySnapshot"},{"label":"to","type":"Rava.Files.DirectorySnapshot"}],"result":"Outcome<List<Rava.Files.Change>,Rava.Files.FilesIssue>","effects":[]},{"code":341,"name":"open file reader","intrinsic":"_rava_files_open_file_reader","parameters":[{"label":"from","type":"RelativePath"},{"label":"using","type":"FileRead"}],"result":"Outcome<Rava.IO.Reader<FileReadIssue,CloseIssue>,FileReadIssue>","effects":["FileRead"]},{"code":342,"name":"create directory","intrinsic":"_rava_files_create_directory","parameters":[{"label":"at","type":"RelativePath"},{"label":"using","type":"FileWrite"}],"result":"Outcome<Rava.Files.ChangeReceipt,Rava.Files.FilesIssue>","effects":["FileWrite"]},{"code":343,"name":"create directories","intrinsic":"_rava_files_create_directories","parameters":[{"label":"at","type":"RelativePath"},{"label":"using","type":"FileWrite"}],"result":"Outcome<Rava.Files.ChangeReceipt,Rava.Files.FilesIssue>","effects":["FileWrite"]},{"code":344,"name":"remove file","intrinsic":"_rava_files_remove_file","parameters":[{"label":"at","type":"RelativePath"},{"label":"using","type":"FileWrite"}],"result":"Outcome<Rava.Files.ChangeReceipt,Rava.Files.FilesIssue>","effects":["FileWrite"]},{"code":345,"name":"remove empty directory","intrinsic":"_rava_files_remove_empty_directory","parameters":[{"label":"at","type":"RelativePath"},{"label":"using","type":"FileWrite"}],"result":"Outcome<Rava.Files.ChangeReceipt,Rava.Files.FilesIssue>","effects":["FileWrite"]},{"code":346,"name":"remove directory tree","intrinsic":"_rava_files_remove_directory_tree","parameters":[{"label":"at","type":"RelativePath"},{"label":"using","type":"FileWrite"}],"result":"Outcome<Rava.Files.ChangeReceipt,Rava.Files.FilesIssue>","effects":["FileWrite"]},{"code":347,"name":"move path","intrinsic":"_rava_files_move_path","parameters":[{"label":"from","type":"RelativePath"},{"label":"to","type":"RelativePath"},{"label":"using","type":"FileWrite"}],"result":"Outcome<Rava.Files.ChangeReceipt,Rava.Files.FilesIssue>","effects":["FileWrite"]},{"code":348,"name":"open file writer","intrinsic":"_rava_files_open_file_writer","parameters":[{"label":"to","type":"RelativePath"},{"label":"using","type":"FileWrite"}],"result":"Outcome<Rava.IO.Writer<FileWriteIssue,WriteReceipt,CloseIssue>,FileWriteIssue>","effects":["FileWrite"]},{"code":349,"name":"make temporary directory","intrinsic":"_rava_files_make_temporary_directory","parameters":[{"label":"inside","type":"RelativePath"},{"label":"using","type":"FileWrite"}],"result":"Outcome<Rava.Files.TemporaryDirectory,Rava.Files.FilesIssue>","effects":["FileWrite"]},{"code":350,"name":"temporary path","intrinsic":"_rava_files_temporary_path","parameters":[{"label":"of","type":"Rava.Files.TemporaryDirectory"}],"result":"RelativePath","effects":[]},{"code":351,"name":"finish temporary directory","intrinsic":"_rava_files_finish_temporary_directory","parameters":[{"label":"directory","type":"Rava.Files.TemporaryDirectory"},{"label":"using","type":"FileWrite"}],"result":"Outcome<Rava.Files.ChangeReceipt,Rava.Files.FilesIssue>","effects":["FileWrite"]},{"code":381,"effects":["FileRead"],"intrinsic":"_rava_files_narrow_file_read_to_file","name":"narrow file read to file","parameters":[{"label":"to","type":"RelativePath"},{"label":"from","type":"FileRead"}],"result":"Outcome<FileRead,Rava.Files.FilesIssue>"},{"code":382,"effects":["FileWrite"],"intrinsic":"_rava_files_narrow_file_write_to_file","name":"narrow file write to file","parameters":[{"label":"to","type":"RelativePath"},{"label":"from","type":"FileWrite"}],"result":"Outcome<FileWrite,Rava.Files.FilesIssue>"},{"code":383,"effects":["FileRead"],"intrinsic":"_rava_files_restrict_file_read","name":"restrict file read","parameters":[{"label":"to","type":"List<Rava.Files.FileReadAction>"},{"label":"from","type":"FileRead"}],"result":"Outcome<FileRead,Rava.Files.FilesIssue>"},{"code":384,"effects":["FileWrite"],"intrinsic":"_rava_files_restrict_file_write","name":"restrict file write","parameters":[{"label":"to","type":"List<Rava.Files.FileWriteAction>"},{"label":"from","type":"FileWrite"}],"result":"Outcome<FileWrite,Rava.Files.FilesIssue>"},{"code":385,"effects":["FileRead"],"intrinsic":"_rava_files_limit_file_read","name":"limit file read","parameters":[{"label":"to","type":"Nat"},{"label":"from","type":"FileRead"}],"result":"Outcome<FileRead,Rava.Files.FilesIssue>"},{"code":386,"effects":["FileWrite"],"intrinsic":"_rava_files_limit_file_write","name":"limit file write","parameters":[{"label":"to","type":"Nat"},{"label":"from","type":"FileWrite"}],"result":"Outcome<FileWrite,Rava.Files.FilesIssue>"},{"code":394,"effects":["FileRead"],"intrinsic":"_rava_files_read_from_file","name":"read from file","parameters":[{"label":"from","type":"Rava.IO.Reader<FileReadIssue,CloseIssue>"},{"label":"maximum","type":"Nat"},{"label":"wait","type":"Rava.IO.Wait"}],"result":"Outcome<Option<Bytes>,Rava.IO.ReadFailure<FileReadIssue>>"},{"code":395,"effects":["FileWrite"],"intrinsic":"_rava_files_write_to_file","name":"write to file","parameters":[{"label":"content","type":"Bytes"},{"label":"to","type":"Rava.IO.Writer<FileWriteIssue,WriteReceipt,CloseIssue>"},{"label":"wait","type":"Rava.IO.Wait"}],"result":"Outcome<Rava.IO.WriteProgress,Rava.IO.WriteFailure<FileWriteIssue>>"},{"code":396,"effects":["FileWrite"],"intrinsic":"_rava_files_flush_file_writer","name":"flush file writer","parameters":[{"label":"writer","type":"Rava.IO.Writer<FileWriteIssue,WriteReceipt,CloseIssue>"},{"label":"wait","type":"Rava.IO.Wait"}],"result":"Outcome<WriteReceipt,Rava.IO.FlushFailure<FileWriteIssue,WriteReceipt>>"},{"code":397,"effects":["FileRead"],"intrinsic":"_rava_files_close_file_reader","name":"close file reader","parameters":[{"label":"reader","type":"Rava.IO.Reader<FileReadIssue,CloseIssue>"}],"result":"Outcome<Unit,Rava.IO.CloseFailure<CloseIssue>>"},{"code":398,"effects":["FileWrite"],"intrinsic":"_rava_files_close_file_writer","name":"close file writer","parameters":[{"label":"writer","type":"Rava.IO.Writer<FileWriteIssue,WriteReceipt,CloseIssue>"}],"result":"Outcome<Unit,Rava.IO.CloseFailure<CloseIssue>>"}],"types":[{"kind":"record","name":"Rava.Files.Change","fields":[{"name":"kind","type":"Rava.Files.ChangeKind"},{"name":"parent","type":"List<Rava.Files.EntryName>"},{"name":"name","type":"Rava.Files.EntryName"}]},{"kind":"variant","name":"Rava.Files.ChangeKind","cases":[{"name":"Added","payload":null},{"name":"Removed","payload":null},{"name":"Modified","payload":null}]},{"kind":"record","name":"Rava.Files.ChangeReceipt","fields":[{"name":"path","type":"RelativePath"},{"name":"entries","type":"Nat"},{"name":"persistence","type":"Persistence"}]},{"kind":"record","name":"Rava.Files.DirectoryEntry","fields":[{"name":"name","type":"Rava.Files.EntryName"},{"name":"kind","type":"Rava.Files.EntryKind"}]},{"kind":"record","name":"Rava.Files.DirectorySnapshot","fields":[{"name":"entries","type":"List<Rava.Files.SnapshotEntry>"}]},{"kind":"variant","name":"Rava.Files.EntryKind","cases":[{"name":"File","payload":null},{"name":"Directory","payload":null},{"name":"Link","payload":null},{"name":"Other","payload":null}]},{"kind":"variant","name":"Rava.Files.EntryName","cases":[{"name":"Text","payload":"String"},{"name":"Raw","payload":"Bytes"}]},{"kind":"record","name":"Rava.Files.FileInfo","fields":[{"name":"kind","type":"Rava.Files.EntryKind"},{"name":"size","type":"Nat"},{"name":"modified","type":"Option<Instant>"}]},{"kind":"variant","name":"Rava.Files.FileReadAction","cases":[{"name":"Read","payload":null},{"name":"Inspect","payload":null},{"name":"List","payload":null}]},{"kind":"variant","name":"Rava.Files.FileWriteAction","cases":[{"name":"Create","payload":null},{"name":"Replace","payload":null},{"name":"Rename","payload":null},{"name":"Remove","payload":null}]},{"kind":"variant","name":"Rava.Files.FilesIssue","cases":[{"name":"Missing","payload":null},{"name":"Denied","payload":null},{"name":"AlreadyExists","payload":null},{"name":"NotADirectory","payload":null},{"name":"IsADirectory","payload":null},{"name":"NotEmpty","payload":null},{"name":"LinkInPath","payload":null},{"name":"TooManyEntries","payload":null},{"name":"UnsupportedGuarantee","payload":null},{"name":"Interrupted","payload":"Rava.Files.Progress"},{"name":"Other","payload":"SafeDiagnostic"},{"name":"InvalidSnapshot","payload":null}]},{"kind":"record","name":"Rava.Files.Progress","fields":[{"name":"completed","type":"Nat"},{"name":"uncertain","type":"Bool"}]},{"kind":"record","name":"Rava.Files.SnapshotEntry","fields":[{"name":"parent","type":"List<Rava.Files.EntryName>"},{"name":"name","type":"Rava.Files.EntryName"},{"name":"kind","type":"Rava.Files.EntryKind"},{"name":"size","type":"Nat"},{"name":"modified","type":"Option<Instant>"}]},{"kind":"record","name":"Rava.Files.TemporaryDirectory","fields":[{"name":"handle","type":"Int"}]},{"kind":"record","name":"Rava.Files.WalkEntry","fields":[{"name":"parent","type":"List<Rava.Files.EntryName>"},{"name":"name","type":"Rava.Files.EntryName"},{"name":"kind","type":"Rava.Files.EntryKind"},{"name":"depth","type":"Nat"}]}]},
                    {"module":"Rava.Toml","operations":[{"code":326,"name":"parse toml","intrinsic":"_rava_toml_parse_toml","parameters":[{"label":"from","type":"String"}],"result":"Outcome<Rava.Toml.TomlDocument,Rava.Toml.TomlIssue>","effects":[]},{"code":327,"name":"render toml","intrinsic":"_rava_toml_render_toml","parameters":[{"label":"value","type":"Rava.Toml.TomlDocument"}],"result":"Outcome<String,Rava.Toml.TomlIssue>","effects":[]}],"types":[{"kind":"record","name":"Rava.Toml.TomlDocument","fields":[{"name":"fields","type":"Dictionary<String,Rava.Toml.TomlValue>"}]},{"kind":"variant","name":"Rava.Toml.TomlIssue","cases":[{"name":"Syntax","payload":"Index"},{"name":"InvalidValue","payload":"Rava.Toml.TomlValueProblem"}]},{"kind":"variant","name":"Rava.Toml.TomlTemporal","cases":[{"name":"OffsetDateTime","payload":"String"},{"name":"LocalDateTime","payload":"String"},{"name":"LocalDate","payload":"String"},{"name":"LocalTime","payload":"String"}]},{"kind":"variant","name":"Rava.Toml.TomlValue","cases":[{"name":"StringValue","payload":"String"},{"name":"IntegerValue","payload":"Int"},{"name":"FloatValue","payload":"Float64"},{"name":"BoolValue","payload":"Bool"},{"name":"TemporalValue","payload":"Rava.Toml.TomlTemporal"},{"name":"ArrayValue","payload":"List<Rava.Toml.TomlValue>"},{"name":"TableValue","payload":"Dictionary<String,Rava.Toml.TomlValue>"}]},{"kind":"variant","name":"Rava.Toml.TomlValueIssue","cases":[{"name":"IntegerRange","payload":null},{"name":"InvalidTemporal","payload":null}]},{"kind":"record","name":"Rava.Toml.TomlValueProblem","fields":[{"name":"at","type":"List<Rava.Codec.CodecPathSegment>"},{"name":"reason","type":"Rava.Toml.TomlValueIssue"}]}]},
                    {"module":"Rava.Csv","operations":[op!(324,"Csv","parse csv",["from"=>"String"],"Outcome<List<List<String>>,Rava.Csv.CsvIssue>"),op!(325,"Csv","render csv",["rows"=>"List<List<String>>"],"Outcome<String,Rava.Csv.CsvIssue>")],"types":[variant("Rava.Csv.CsvIssue",&[("Unexpected",Some("Rava.Csv.CsvLocation")),("UnclosedQuote",Some("Rava.Csv.CsvLocation")),("EmptyRow",Some("Index"))]),record("Rava.Csv.CsvLocation",&[("at","Index"),("row","Index"),("column","Index")])]},
                    { "module": "Rava.Http", "operations": [
    op!(315, "Http", "header name", ["from" => "String"], "Outcome<Rava.Http.HeaderName,Rava.Http.HeaderNameIssue>"),
    op!(316, "Http", "header name text", ["value" => "Rava.Http.HeaderName"], "String"),
    op!(317, "Http", "header value", ["from" => "String"], "Outcome<Rava.Http.HeaderValue,Rava.Http.HeaderValueIssue>"),
    op!(318, "Http", "header value text", ["value" => "Rava.Http.HeaderValue"], "String"),
    op!(319, "Http", "cookie", ["name" => "String", "value" => "String"], "Outcome<Rava.Http.Cookie,Rava.Http.CookieIssue>"),
    op!(320, "Http", "cookie name", ["of" => "Rava.Http.Cookie"], "String"),
    op!(321, "Http", "cookie value", ["of" => "Rava.Http.Cookie"], "String"),
    op!(322, "Http", "cookie header", ["from" => "List<Rava.Http.Cookie>"], "Rava.Http.HeaderValue"),
    op!(323, "Http", "parse cookie header", ["from" => "Rava.Http.HeaderValue"], "Outcome<List<Rava.Http.Cookie>,Rava.Http.CookieHeaderIssue>")
    ], "types": [
    {"kind": "opaque", "name": "Rava.Http.Cookie", "binding": "KernelCookie"},
    variant("Rava.Http.CookieHeaderIssue", &[("MissingEquals", Some("Rava.String.UnexpectedScalar")), ("InvalidName", Some("Rava.String.UnexpectedScalar")), ("InvalidValue", Some("Rava.String.UnexpectedScalar"))]),
    variant("Rava.Http.CookieIssue", &[("InvalidName", Some("Rava.String.UnexpectedScalar")), ("InvalidValue", Some("Rava.String.UnexpectedScalar"))]),
    record("Rava.Http.Header", &[("name", "Rava.Http.HeaderName"), ("value", "Rava.Http.HeaderValue")]),
    {"kind": "opaque", "name": "Rava.Http.HeaderName", "binding": "KernelHeaderName"},
    variant("Rava.Http.HeaderNameIssue", &[("InvalidScalar", Some("Rava.String.UnexpectedScalar"))]),
    {"kind": "opaque", "name": "Rava.Http.HeaderValue", "binding": "KernelHeaderValue"},
    variant("Rava.Http.HeaderValueIssue", &[("InvalidScalar", Some("Rava.String.UnexpectedScalar"))])
    ]},
                    { "module": "Rava.Database", "operations": [
    requiring(op!(418, "Database", "lease database", ["using" => "Rava.Database.DatabaseGrant", "wait" => "Rava.IO.Wait"], "Outcome<Rava.Database.Lease,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>"), &["FileRead", "FileWrite", "Network", "State"]),
    requiring(op!(419, "Database", "execute statement", ["value" => "Rava.Database.Statement", "in" => "Rava.Database.Lease", "wait" => "Rava.IO.Wait"], "Outcome<Rava.Database.Executed,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>"), &["FileRead", "FileWrite", "Network", "State"]),
    requiring(op!(420, "Database", "query rows", ["for" => "Rava.Database.Statement", "in" => "Rava.Database.Lease", "wait" => "Rava.IO.Wait"], "Outcome<Rava.Database.Cursor,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>"), &["FileRead", "FileWrite", "Network", "State"]),
    requiring(op!(421, "Database", "next row", ["in" => "Rava.Database.Cursor", "wait" => "Rava.IO.Wait"], "Outcome<Rava.Database.RowStep,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>"), &["FileRead", "FileWrite", "Network", "State"]),
    requiring(op!(422, "Database", "finish rows", ["in" => "Rava.Database.Cursor", "wait" => "Rava.IO.Wait"], "Outcome<Rava.Database.FinishedRows,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>"), &["FileRead", "FileWrite", "Network", "State"]),
    requiring(op!(423, "Database", "abandon rows", ["in" => "Rava.Database.Cursor"], "Outcome<Rava.Database.CloseReceipt,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>"), &["FileRead", "FileWrite", "Network", "State"]),
    requiring(op!(424, "Database", "begin transaction", ["in" => "Rava.Database.Lease", "options" => "Rava.Database.TransactionOptions", "wait" => "Rava.IO.Wait"], "Outcome<Rava.Database.Lease,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>"), &["FileRead", "FileWrite", "Network", "State"]),
    requiring(op!(425, "Database", "commit transaction", ["in" => "Rava.Database.Lease", "wait" => "Rava.IO.Wait"], "Outcome<Rava.Database.Executed,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>"), &["FileRead", "FileWrite", "Network", "State"]),
    requiring(op!(426, "Database", "rollback transaction", ["in" => "Rava.Database.Lease", "wait" => "Rava.IO.Wait"], "Outcome<Rava.Database.Executed,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>"), &["FileRead", "FileWrite", "Network", "State"]),
    requiring(op!(427, "Database", "release database", ["in" => "Rava.Database.Lease", "wait" => "Rava.IO.Wait"], "Outcome<Rava.Database.CloseReceipt,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>"), &["FileRead", "FileWrite", "Network", "State"]),
    requiring(op!(428, "Database", "close database", ["in" => "Rava.Database.Lease"], "Outcome<Rava.Database.CloseReceipt,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>"), &["FileRead", "FileWrite", "Network", "State"]),
    op!(429, "Database", "column value", ["at" => "Index", "in" => "Rava.Database.Row"], "Outcome<Rava.Database.SqlValue,Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>>"),
    op!(430, "Database", "named column", ["named" => "String", "in" => "Rava.Database.Row"], "Outcome<Option<Rava.Database.SqlValue>,Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>>"),
    op!(431, "Database", "column integer", ["from" => "Rava.Database.SqlValue"], "Outcome<Int,Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>>"),
    op!(432, "Database", "column string", ["from" => "Rava.Database.SqlValue"], "Outcome<String,Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>>"),
    op!(433, "Database", "column bytes", ["from" => "Rava.Database.SqlValue"], "Outcome<Bytes,Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>>"),
    op!(434, "Database", "column decimal", ["from" => "Rava.Database.SqlValue"], "Outcome<FiniteDecimal,Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>>"),
    op!(435, "Database", "at database column", ["at" => "Index", "failure" => "Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>"], "Rava.Failure.Failure<Rava.Database.RowIssue,Rava.Database.RowContext>"),
    requiring(op!(436, "Database", "migration status", ["for" => "Rava.Database.MigrationPlan", "using" => "Rava.Database.DatabaseGrant", "wait" => "Rava.IO.Wait"], "Outcome<Rava.Database.MigrationStatus,Rava.Failure.Failure<Rava.Database.MigrationIssue,Rava.Database.MigrationContext>>"), &["FileRead", "FileWrite", "Network", "State"]),
    requiring(op!(437, "Database", "apply migrations", ["in" => "Rava.Database.MigrationPlan", "using" => "Rava.Database.DatabaseGrant", "wait" => "Rava.IO.Wait"], "Outcome<Rava.Database.MigrationReport,Rava.Failure.Failure<Rava.Database.MigrationIssue,Rava.Database.MigrationContext>>"), &["FileRead", "FileWrite", "Network", "State"]),
    op!(438, "Database", "select database", ["named" => "String", "create" => "Bool", "from" => "Rava.Database.DatabaseGrant"], "Outcome<Rava.Database.DatabaseGrant,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>"),
    op!(439, "Database", "restrict database", ["actions" => "List<Rava.Database.DatabaseAction>", "from" => "Rava.Database.DatabaseGrant"], "Outcome<Rava.Database.DatabaseGrant,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>"),
    op!(440, "Database", "limit database storage", ["to" => "Nat", "from" => "Rava.Database.DatabaseGrant"], "Outcome<Rava.Database.DatabaseGrant,Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>>")
    ], "types": [
    record("Rava.Database.CleanupFailure", &[("phase", "Rava.Database.CleanupIssue"), ("reason", "Rava.Database.DatabaseIssue")]),
    variant("Rava.Database.CleanupIssue", &[("Rollback", None), ("Reset", None), ("Close", None)]),
    record("Rava.Database.CloseReceipt", &[("reused", "Bool"), ("transaction", "Rava.Database.Commitment")]),
    record("Rava.Database.Column", &[("name", "String"), ("native_type", "String")]),
    record("Rava.Database.CommandReceipt", &[("affected", "Option<Nat>"), ("commitment", "Rava.Database.Commitment")]),
    variant("Rava.Database.Commitment", &[("NotSubmitted", None), ("InTransaction", None), ("Committed", None), ("RolledBack", None), ("Unknown", None)]),
    record("Rava.Database.Cursor", &[("handle", "Int")]),
    variant("Rava.Database.DatabaseAction", &[("Read", None), ("Write", None), ("Create", None), ("Migrate", None)]),
    record("Rava.Database.DatabaseContext", &[("operation", "Rava.Database.DatabaseOperation"), ("driver", "Rava.Database.Driver"), ("commitment", "Rava.Database.Commitment"), ("delivered_rows", "Nat"), ("code", "Option<String>"), ("sql_offset", "Option<Nat>"), ("origin", "Rava.Failure.Origin"), ("cleanup", "List<Rava.Database.CleanupFailure>")]),
    {"kind": "opaque", "name": "Rava.Database.DatabaseGrant", "binding": "KernelDatabaseGrant"},
    variant("Rava.Database.DatabaseIssue", &[("Denied", None), ("Unavailable", None), ("InvalidWait", None), ("WouldBlock", None), ("DeadlineExceeded", None), ("Cancelled", None), ("InvalidState", None), ("InvalidStatement", None), ("UnsupportedStatement", None), ("ParameterCount", None), ("ParameterType", Some("Index")), ("OutOfRange", Some("Index")), ("UnsupportedType", Some("Index")), ("InvalidEncoding", Some("Index")), ("LimitExceeded", Some("Rava.Database.DatabaseLimit")), ("Busy", None), ("Conflict", None), ("Constraint", None), ("Authentication", None), ("Transport", None), ("Protocol", None), ("Storage", None)]),
    variant("Rava.Database.DatabaseLimit", &[("SqlBytes", None), ("Parameters", None), ("Columns", None), ("ValueBytes", None), ("RowBytes", None), ("Rows", None), ("ResultBytes", None), ("NativeBytes", None), ("Work", None), ("Pool", None), ("Migrations", None), ("Storage", None)]),
    variant("Rava.Database.DatabaseOperation", &[("Acquire", None), ("Execute", None), ("Query", None), ("Next", None), ("Finish", None), ("Begin", None), ("Commit", None), ("Rollback", None), ("Release", None), ("Close", None), ("Abandon", None), ("Migrate", None)]),
    variant("Rava.Database.Driver", &[("SQLite", None), ("PostgreSQL17", None)]),
    record("Rava.Database.Executed", &[("lease", "Rava.Database.Lease"), ("receipt", "Rava.Database.CommandReceipt")]),
    record("Rava.Database.FinishedRows", &[("lease", "Rava.Database.Lease"), ("receipt", "Rava.Database.CommandReceipt")]),
    variant("Rava.Database.Isolation", &[("ReadCommitted", None), ("RepeatableRead", None), ("Serializable", None)]),
    record("Rava.Database.Lease", &[("handle", "Int")]),
    record("Rava.Database.Migration", &[("id", "String"), ("statements", "List<String>")]),
    record("Rava.Database.MigrationContext", &[("completed", "List<Rava.Database.MigrationRecord>"), ("uncertain", "Option<Rava.Database.MigrationRecord>")]),
    variant("Rava.Database.MigrationIssue", &[("InvalidPlan", None), ("HistoryMismatch", None), ("JournalInvalid", None), ("Database", Some("Rava.Failure.Failure<Rava.Database.DatabaseIssue,Rava.Database.DatabaseContext>"))]),
    record("Rava.Database.MigrationPlan", &[("namespace", "String"), ("steps", "List<Rava.Database.Migration>")]),
    record("Rava.Database.MigrationRecord", &[("id", "String"), ("checksum", "Bytes")]),
    record("Rava.Database.MigrationReport", &[("applied_now", "List<Rava.Database.MigrationRecord>"), ("already_applied", "Nat")]),
    record("Rava.Database.MigrationStatus", &[("applied", "List<Rava.Database.MigrationRecord>"), ("pending", "List<String>")]),
    variant("Rava.Database.Parameter", &[("Null", Some("Rava.Database.SqlType")), ("Boolean", Some("Bool")), ("Integer", Some("Int")), ("Decimal", Some("FiniteDecimal")), ("Approximate", Some("Float64")), ("Characters", Some("String")), ("Binary", Some("Bytes"))]),
    record("Rava.Database.Row", &[("columns", "List<Rava.Database.Column>"), ("values", "List<Rava.Database.SqlValue>")]),
    record("Rava.Database.RowContext", &[("at", "Option<Index>")]),
    variant("Rava.Database.RowIssue", &[("MalformedRow", None), ("MissingColumn", None), ("AmbiguousColumn", None), ("NullDisallowed", None), ("WrongKind", Some("Rava.Database.SqlType"))]),
    record("Rava.Database.RowStep", &[("cursor", "Rava.Database.Cursor"), ("row", "Option<Rava.Database.Row>")]),
    variant("Rava.Database.SqlType", &[("Boolean", None), ("Integer", None), ("Decimal", None), ("Approximate", None), ("Characters", None), ("Binary", None)]),
    variant("Rava.Database.SqlValue", &[("Null", None), ("Boolean", Some("Bool")), ("Integer", Some("Int")), ("Decimal", Some("FiniteDecimal")), ("Approximate", Some("Float64")), ("Characters", Some("String")), ("Binary", Some("Bytes"))]),
    record("Rava.Database.Statement", &[("sql", "String"), ("parameters", "List<Rava.Database.Parameter>")]),
    record("Rava.Database.TransactionOptions", &[("isolation", "Rava.Database.Isolation"), ("read_only", "Bool")])
    ]},
                    { "module": "Rava.Decisions", "operations": [
    requiring(op!(442, "Decisions", "decide", ["questions" => "List<Rava.Decisions.Question>", "from" => "List<Rava.Decisions.Evidence>", "using" => "ProviderGrant"], "Outcome<Rava.Decisions.Decisions,Rava.Decisions.DecisionIssue>"), &["Network"]),
    op!(443, "Decisions", "decode image", ["from" => "Bytes"], "Outcome<Rava.Decisions.Image,Rava.Decisions.ImageIssue>")
    ], "types": [
    variant("Rava.Decisions.Answer", &[("Probability", Some("Rava.Decisions.PredicateAnswer")), ("Chosen", Some("Rava.Decisions.ChoiceAnswer")), ("Scored", Some("Rava.Decisions.ScoreAnswer")), ("Declined", Some("String"))]),
    record("Rava.Decisions.Choice", &[("value", "String"), ("meaning", "String")]),
    record("Rava.Decisions.ChoiceAnswer", &[("name", "String"), ("choice", "String"), ("probabilities", "List<Rava.Decisions.Likelihood>"), ("confidence", "Number")]),
    record("Rava.Decisions.ChoiceQuestion", &[("name", "String"), ("ask", "String"), ("choices", "List<Rava.Decisions.Choice>"), ("image", "Option<Rava.Decisions.Image>")]),
    variant("Rava.Decisions.DecisionIssue", &[("InvalidQuestion", Some("Rava.Decisions.QuestionProblem")), ("InvalidCredential", None), ("Denied", None), ("RateLimited", Some("RetryAdvice")), ("QuotaExhausted", None), ("Unavailable", None), ("DeadlineExceeded", Some("CommitState")), ("Cancelled", Some("CommitState")), ("InvalidResponse", None), ("Other", Some("SafeDiagnostic")), ("MissingCredential", None), ("InvalidConfiguration", None)]),
    record("Rava.Decisions.Decisions", &[("answers", "List<Rava.Decisions.Answer>"), ("provenance", "ServiceProvenance")]),
    variant("Rava.Decisions.Evidence", &[("Words", Some("Text")), ("Picture", Some("Rava.Decisions.Image")), ("Data", Some("Json"))]),
    record("Rava.Decisions.Image", &[("format", "Rava.Decisions.ImageFormat"), ("width", "Nat"), ("height", "Nat"), ("bytes", "Bytes")]),
    variant("Rava.Decisions.ImageFormat", &[("Png", None), ("Jpeg", None), ("Gif", None), ("Webp", None)]),
    variant("Rava.Decisions.ImageIssue", &[("UnsupportedFormat", None), ("Damaged", None), ("TooLarge", None)]),
    record("Rava.Decisions.Level", &[("label", "String"), ("meaning", "String")]),
    record("Rava.Decisions.Likelihood", &[("value", "String"), ("probability", "Number")]),
    record("Rava.Decisions.PredicateAnswer", &[("name", "String"), ("probability", "Number")]),
    record("Rava.Decisions.PredicateQuestion", &[("name", "String"), ("ask", "String"), ("image", "Option<Rava.Decisions.Image>")]),
    variant("Rava.Decisions.Question", &[("Predicate", Some("Rava.Decisions.PredicateQuestion")), ("Choice", Some("Rava.Decisions.ChoiceQuestion")), ("Score", Some("Rava.Decisions.ScoreQuestion"))]),
    record("Rava.Decisions.QuestionProblem", &[("name", "String"), ("problem", "String")]),
    record("Rava.Decisions.ScoreAnswer", &[("name", "String"), ("score", "Number"), ("probabilities", "List<Rava.Decisions.Likelihood>"), ("confidence", "Number")]),
    record("Rava.Decisions.ScoreQuestion", &[("name", "String"), ("ask", "String"), ("levels", "List<Rava.Decisions.Level>"), ("image", "Option<Rava.Decisions.Image>")])
    ]},
                    { "module": "Rava.HttpClient", "operations": [
    requiring(op!(403, "HttpClient", "send request", ["request" => "Rava.HttpClient.Request", "using" => "Rava.HttpClient.HttpGrant", "wait" => "Rava.IO.Wait"], "Outcome<Rava.HttpClient.Response,Rava.Failure.Failure<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpContext>>"), &["Network"]),
    requiring(op!(404, "HttpClient", "open response", ["request" => "Rava.HttpClient.Request", "using" => "Rava.HttpClient.HttpGrant", "wait" => "Rava.IO.Wait"], "Outcome<Rava.HttpClient.StreamedResponse,Rava.Failure.Failure<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpContext>>"), &["Network"]),
    requiring(op!(405, "HttpClient", "open upload", ["request" => "Rava.HttpClient.Request", "length" => "Option<Nat>", "using" => "Rava.HttpClient.HttpGrant", "wait" => "Rava.IO.Wait"], "Outcome<Rava.HttpClient.Upload,Rava.Failure.Failure<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpContext>>"), &["Network"]),
    requiring(op!(406, "HttpClient", "finish upload", ["upload" => "Rava.HttpClient.Upload", "wait" => "Rava.IO.Wait"], "Outcome<Rava.HttpClient.StreamedResponse,Rava.Failure.Failure<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpContext>>"), &["Network"]),
    op!(407, "HttpClient", "redirect target", ["status" => "Nat", "headers" => "List<Rava.HttpClient.ReceivedHeader>", "from" => "Rava.Url.Url"], "Option<Rava.Url.Url>"),
    requiring(op!(408, "HttpClient", "read from response", ["from" => "Rava.IO.Reader<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpIssue>", "maximum" => "Nat", "wait" => "Rava.IO.Wait"], "Outcome<Option<Bytes>,Rava.IO.ReadFailure<Rava.HttpClient.HttpIssue>>"), &["Network"]),
    requiring(op!(409, "HttpClient", "close response reader", ["reader" => "Rava.IO.Reader<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpIssue>"], "Outcome<Unit,Rava.IO.CloseFailure<Rava.HttpClient.HttpIssue>>"), &["Network"]),
    requiring(op!(410, "HttpClient", "write to upload", ["content" => "Bytes", "to" => "Rava.IO.Writer<Rava.HttpClient.HttpIssue,Rava.HttpClient.UploadReceipt,Rava.HttpClient.HttpIssue>", "wait" => "Rava.IO.Wait"], "Outcome<Rava.IO.WriteProgress,Rava.IO.WriteFailure<Rava.HttpClient.HttpIssue>>"), &["Network"]),
    requiring(op!(411, "HttpClient", "flush upload", ["writer" => "Rava.IO.Writer<Rava.HttpClient.HttpIssue,Rava.HttpClient.UploadReceipt,Rava.HttpClient.HttpIssue>", "wait" => "Rava.IO.Wait"], "Outcome<Rava.HttpClient.UploadReceipt,Rava.IO.FlushFailure<Rava.HttpClient.HttpIssue,Rava.HttpClient.UploadReceipt>>"), &["Network"]),
    requiring(op!(412, "HttpClient", "abandon upload", ["upload" => "Rava.HttpClient.Upload"], "Outcome<Unit,Rava.IO.CloseFailure<Rava.HttpClient.HttpIssue>>"), &["Network"]),
    requiring(op!(413, "HttpClient", "narrow http to origins", ["origins" => "List<Rava.Url.Url>", "from" => "Rava.HttpClient.HttpGrant"], "Outcome<Rava.HttpClient.HttpGrant,Rava.HttpClient.HttpIssue>"), &["Network"]),
    requiring(op!(414, "HttpClient", "narrow http to paths", ["prefixes" => "List<String>", "from" => "Rava.HttpClient.HttpGrant"], "Outcome<Rava.HttpClient.HttpGrant,Rava.HttpClient.HttpIssue>"), &["Network"]),
    requiring(op!(415, "HttpClient", "restrict http", ["methods" => "List<Rava.HttpClient.Method>", "actions" => "List<Rava.HttpClient.HttpAction>", "from" => "Rava.HttpClient.HttpGrant"], "Outcome<Rava.HttpClient.HttpGrant,Rava.HttpClient.HttpIssue>"), &["Network"]),
    requiring(op!(416, "HttpClient", "limit http uploads", ["to" => "Nat", "from" => "Rava.HttpClient.HttpGrant"], "Outcome<Rava.HttpClient.HttpGrant,Rava.HttpClient.HttpIssue>"), &["Network"]),
    requiring(op!(417, "HttpClient", "limit http downloads", ["to" => "Nat", "from" => "Rava.HttpClient.HttpGrant"], "Outcome<Rava.HttpClient.HttpGrant,Rava.HttpClient.HttpIssue>"), &["Network"])
    ], "types": [
    variant("Rava.HttpClient.Commitment", &[("NotSubmitted", None), ("Unknown", None)]),
    variant("Rava.HttpClient.HttpAction", &[("Request", None), ("SendBody", None), ("ReceiveBody", None)]),
    record("Rava.HttpClient.HttpContext", &[("commitment", "Rava.HttpClient.Commitment")]),
    {"kind": "opaque", "name": "Rava.HttpClient.HttpGrant", "binding": "KernelHttpGrant"},
    variant("Rava.HttpClient.HttpIssue", &[("Denied", None), ("OriginNotGranted", None), ("SchemeNotGranted", None), ("PortNotGranted", None), ("MethodNotGranted", None), ("PathNotGranted", None), ("ActionNotGranted", None), ("ProtectedDestination", None), ("CredentialInUrl", None), ("ReservedHeader", None), ("UploadTooLarge", None), ("IncompleteUpload", None), ("AddressRefused", None), ("Unavailable", None), ("TlsFailure", None), ("InvalidResponse", None), ("ResponseTooLarge", None), ("HeadersTooLarge", None), ("UnsupportedScope", None), ("UnsupportedWait", None), ("DeadlineExceeded", None), ("Cancelled", None), ("Busy", None), ("UnsupportedEncoding", None), ("ProxyRefused", None)]),
    variant("Rava.HttpClient.Method", &[("Get", None), ("Head", None), ("Post", None), ("Put", None), ("Patch", None), ("Delete", None), ("Options", None)]),
    record("Rava.HttpClient.ReceivedHeader", &[("name", "Rava.Http.HeaderName"), ("value", "Bytes")]),
    record("Rava.HttpClient.Request", &[("method", "Rava.HttpClient.Method"), ("url", "Rava.Url.Url"), ("headers", "List<Rava.Http.Header>"), ("body", "Bytes")]),
    record("Rava.HttpClient.Response", &[("status", "Nat"), ("headers", "List<Rava.HttpClient.ReceivedHeader>"), ("body", "Bytes")]),
    record("Rava.HttpClient.StreamedResponse", &[("status", "Nat"), ("headers", "List<Rava.HttpClient.ReceivedHeader>"), ("body", "Rava.IO.Reader<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpIssue>")]),
    record("Rava.HttpClient.Upload", &[("body", "Rava.IO.Writer<Rava.HttpClient.HttpIssue,Rava.HttpClient.UploadReceipt,Rava.HttpClient.HttpIssue>")]),
    record("Rava.HttpClient.UploadReceipt", &[("sent", "Nat")])
    ]},
                        {
                            "module": "Rava.Random",
                            "operations": [
                                op!(140, "Random", "seeded generator", ["from" => "Bytes"], "Outcome<Rava.Random.Generator,Rava.Random.RandomIssue>"),
                                op!(141, "Random", "generate bytes", ["count" => "Nat", "using" => "Rava.Random.Generator"], "Outcome<Rava.Random.GeneratedBytes,Rava.Random.RandomIssue>"),
                            ],
                            "types": [
                                record("Rava.Random.GeneratedBytes", &[("value", "Bytes"), ("next", "Rava.Random.Generator")]),
                                {"kind": "opaque", "name": "Rava.Random.Generator", "binding": "KernelGenerator"},
                                variant("Rava.Random.RandomIssue", &[("InvalidSeed", None), ("TooLarge", None), ("Exhausted", None)]),
                            ],
                        },
                        {
                            "module": "Rava.Security",
                            "operations": [
                                op!(158, "Security", "digest bytes", ["from" => "Bytes"], "Outcome<Rava.Security.Digest,Rava.Security.SecurityIssue>"),
                                op!(159, "Security", "read digest", ["from" => "Bytes"], "Outcome<Rava.Security.Digest,Rava.Security.SecurityIssue>"),
                                op!(160, "Security", "digest content", ["value" => "Rava.Security.Digest"], "Bytes"),
                                op!(161, "Security", "read verification key", ["from" => "Bytes"], "Outcome<Rava.Security.VerificationKey,Rava.Security.SecurityIssue>"),
                                op!(162, "Security", "verification key bytes", ["value" => "Rava.Security.VerificationKey"], "Bytes"),
                                op!(163, "Security", "read signature", ["from" => "Bytes"], "Outcome<Rava.Security.Signature,Rava.Security.SecurityIssue>"),
                                op!(164, "Security", "signature bytes", ["value" => "Rava.Security.Signature"], "Bytes"),
                                op!(165, "Security", "verify signature", ["value" => "Rava.Security.Signature", "for" => "Bytes", "context" => "Bytes", "using" => "Rava.Security.VerificationKey"], "Outcome<Bool,Rava.Security.SecurityIssue>"),
                                op!(166, "Security", "read authenticator", ["from" => "Bytes"], "Outcome<Rava.Security.Authenticator,Rava.Security.SecurityIssue>"),
                                op!(167, "Security", "authenticator bytes", ["value" => "Rava.Security.Authenticator"], "Bytes"),
                                op!(168, "Security", "read sealed bytes", ["from" => "Bytes"], "Outcome<Rava.Security.SealedBytes,Rava.Security.SecurityIssue>"),
                                op!(169, "Security", "sealed bytes", ["value" => "Rava.Security.SealedBytes"], "Bytes"),
                                op!(170, "Security", "read password record", ["from" => "Bytes"], "Outcome<Rava.Security.PasswordRecord,Rava.Security.SecurityIssue>"),
                                op!(171, "Security", "password record bytes", ["value" => "Rava.Security.PasswordRecord"], "Bytes"),
                                op!(172, "Security", "identifier bytes", ["value" => "Rava.Security.Identifier"], "Bytes"),
                                op!(173, "Security", "read identifier", ["from" => "Bytes"], "Outcome<Rava.Security.Identifier,Rava.Security.SecurityIssue>"),
                                requiring(op!(174, "Security", "secure bytes", ["count" => "Nat", "using" => "Rava.Security.EntropyGrant"], "Outcome<Bytes,Rava.Security.EntropyIssue>"), &["Random"]),
                                requiring(op!(175, "Security", "new identifier", ["using" => "Rava.Security.EntropyGrant"], "Outcome<Rava.Security.Identifier,Rava.Security.EntropyIssue>"), &["Random"]),
                                requiring(op!(176, "Security", "protect bytes", ["value" => "Bytes", "using" => "Rava.Security.SecretGrant"], "Outcome<Rava.Security.Secret,Rava.Security.SecretIssue>"), &["Secret"]),
                                requiring(op!(177, "Security", "open secret", ["named" => "String", "using" => "Rava.Security.SecretGrant"], "Outcome<Rava.Security.Secret,Rava.Security.SecretIssue>"), &["Secret"]),
                                requiring(op!(178, "Security", "open encryption key", ["named" => "String", "using" => "Rava.Security.SecretGrant"], "Outcome<Rava.Security.EncryptionKey,Rava.Security.SecretIssue>"), &["Secret"]),
                                requiring(op!(179, "Security", "open authentication key", ["named" => "String", "using" => "Rava.Security.SecretGrant"], "Outcome<Rava.Security.AuthenticationKey,Rava.Security.SecretIssue>"), &["Secret"]),
                                requiring(op!(180, "Security", "open signing key", ["named" => "String", "using" => "Rava.Security.SecretGrant"], "Outcome<Rava.Security.SigningKey,Rava.Security.SecretIssue>"), &["Secret"]),
                                requiring(op!(181, "Security", "new encryption key", ["using" => "Rava.Security.SecretGrant", "entropy" => "Rava.Security.EntropyGrant"], "Outcome<Rava.Security.EncryptionKey,Rava.Security.SecurityIssue>"), &["Random", "Secret"]),
                                requiring(op!(182, "Security", "new authentication key", ["using" => "Rava.Security.SecretGrant", "entropy" => "Rava.Security.EntropyGrant"], "Outcome<Rava.Security.AuthenticationKey,Rava.Security.SecurityIssue>"), &["Random", "Secret"]),
                                requiring(op!(183, "Security", "new signing key", ["using" => "Rava.Security.SecretGrant", "entropy" => "Rava.Security.EntropyGrant"], "Outcome<Rava.Security.SigningKey,Rava.Security.SecurityIssue>"), &["Random", "Secret"]),
                                requiring(op!(184, "Security", "verification key", ["for" => "Rava.Security.SigningKey"], "Outcome<Rava.Security.VerificationKey,Rava.Security.SecurityIssue>"), &["Secret"]),
                                requiring(op!(185, "Security", "authenticate bytes", ["content" => "Bytes", "context" => "Bytes", "using" => "Rava.Security.AuthenticationKey"], "Outcome<Rava.Security.Authenticator,Rava.Security.SecurityIssue>"), &["Secret"]),
                                requiring(op!(186, "Security", "verify authenticator", ["value" => "Rava.Security.Authenticator", "for" => "Bytes", "context" => "Bytes", "using" => "Rava.Security.AuthenticationKey"], "Outcome<Bool,Rava.Security.SecurityIssue>"), &["Secret"]),
                                requiring(op!(187, "Security", "sign bytes", ["content" => "Bytes", "context" => "Bytes", "using" => "Rava.Security.SigningKey"], "Outcome<Rava.Security.Signature,Rava.Security.SecurityIssue>"), &["Secret"]),
                                requiring(op!(188, "Security", "seal bytes", ["content" => "Bytes", "context" => "Bytes", "using" => "Rava.Security.EncryptionKey", "entropy" => "Rava.Security.EntropyGrant"], "Outcome<Rava.Security.SealedBytes,Rava.Security.SecurityIssue>"), &["Random", "Secret"]),
                                requiring(op!(189, "Security", "open bytes", ["from" => "Rava.Security.SealedBytes", "context" => "Bytes", "using" => "Rava.Security.EncryptionKey"], "Outcome<Bytes,Rava.Security.SecurityIssue>"), &["Secret"]),
                                requiring(op!(190, "Security", "password record", ["for" => "Rava.Security.Secret", "entropy" => "Rava.Security.EntropyGrant"], "Outcome<Rava.Security.PasswordRecord,Rava.Security.SecurityIssue>"), &["Random", "Secret"]),
                                requiring(op!(191, "Security", "verify password", ["value" => "Rava.Security.Secret", "against" => "Rava.Security.PasswordRecord"], "Outcome<Bool,Rava.Security.SecurityIssue>"), &["Secret"]),
                                requiring(op!(192, "Security", "export secret", ["value" => "Rava.Security.Secret", "using" => "Rava.Security.SecretExportGrant"], "Outcome<Bytes,Rava.Security.SecretIssue>"), &["Secret"]),
                                requiring(op!(193, "Security", "export encryption key", ["value" => "Rava.Security.EncryptionKey", "using" => "Rava.Security.SecretExportGrant"], "Outcome<Bytes,Rava.Security.SecretIssue>"), &["Secret"]),
                                requiring(op!(194, "Security", "export authentication key", ["value" => "Rava.Security.AuthenticationKey", "using" => "Rava.Security.SecretExportGrant"], "Outcome<Bytes,Rava.Security.SecretIssue>"), &["Secret"]),
                                requiring(op!(195, "Security", "export signing key", ["value" => "Rava.Security.SigningKey", "using" => "Rava.Security.SecretExportGrant"], "Outcome<Bytes,Rava.Security.SecretIssue>"), &["Secret"]),
                                requiring(op!(196, "Security", "destroy secret", ["value" => "Rava.Security.Secret"], "Unit"), &["Secret"]),
                                requiring(op!(197, "Security", "destroy encryption key", ["value" => "Rava.Security.EncryptionKey"], "Unit"), &["Secret"]),
                                requiring(op!(198, "Security", "destroy authentication key", ["value" => "Rava.Security.AuthenticationKey"], "Unit"), &["Secret"]),
                                requiring(op!(199, "Security", "destroy signing key", ["value" => "Rava.Security.SigningKey"], "Unit"), &["Secret"]),
                            ],
                            "types": [
                                record("Rava.Security.AuthenticationKey", &[("handle", "Int")]),
                                {"kind": "opaque", "name": "Rava.Security.Authenticator", "binding": "KernelAuthenticator"},
                                {"kind": "opaque", "name": "Rava.Security.Digest", "binding": "KernelDigest"},
                                record("Rava.Security.EncryptionKey", &[("handle", "Int")]),
                                {"kind": "opaque", "name": "Rava.Security.EntropyGrant", "binding": "KernelEntropyGrant"},
                                variant("Rava.Security.EntropyIssue", &[("Denied", None), ("TooLarge", None), ("QuotaExceeded", None), ("Unavailable", None), ("Cancelled", None)]),
                                {"kind": "opaque", "name": "Rava.Security.Identifier", "binding": "KernelIdentifier"},
                                {"kind": "opaque", "name": "Rava.Security.PasswordRecord", "binding": "KernelPasswordRecord"},
                                {"kind": "opaque", "name": "Rava.Security.SealedBytes", "binding": "KernelSealedBytes"},
                                record("Rava.Security.Secret", &[("handle", "Int")]),
                                {"kind": "opaque", "name": "Rava.Security.SecretExportGrant", "binding": "KernelSecretExportGrant"},
                                {"kind": "opaque", "name": "Rava.Security.SecretGrant", "binding": "KernelSecretGrant"},
                                variant("Rava.Security.SecretIssue", &[("Denied", None), ("Missing", None), ("InvalidMaterial", None), ("TooLarge", None), ("QuotaExceeded", None), ("Busy", None), ("Cancelled", None)]),
                                variant("Rava.Security.SecurityIssue", &[("Malformed", None), ("UnsupportedProfile", None), ("TooLarge", None), ("AuthenticationFailed", None), ("SecretFailure", Some("Rava.Security.SecretIssue")), ("EntropyFailure", Some("Rava.Security.EntropyIssue")), ("Cancelled", None)]),
                                {"kind": "opaque", "name": "Rava.Security.Signature", "binding": "KernelSignature"},
                                record("Rava.Security.SigningKey", &[("handle", "Int")]),
                                {"kind": "opaque", "name": "Rava.Security.VerificationKey", "binding": "KernelVerificationKey"},
                            ],
                        },
                        {
                            "module": "Rava.Statistics",
                            "operations": [
                                op!(271, "Statistics", "approximate total", ["in" => "List<Float64>"], "Float64"),
                                op!(272, "Statistics", "approximate average", ["in" => "List<Float64>"], "Option<Float64>"),
                                op!(273, "Statistics", "approximate variance", ["in" => "List<Float64>", "policy" => "Rava.Statistics.VariancePolicy"], "Option<Float64>"),
                                op!(274, "Statistics", "approximate standard deviation", ["in" => "List<Float64>", "policy" => "Rava.Statistics.VariancePolicy"], "Option<Float64>"),
                                op!(275, "Statistics", "approximate median", ["in" => "List<Float64>"], "Option<Float64>"),
                                op!(276, "Statistics", "approximate quantile", ["in" => "List<Float64>", "at" => "Number", "policy" => "Rava.Statistics.QuantilePolicy"], "Outcome<Option<Float64>,Rava.Statistics.QuantileIssue>"),
                                op!(277, "Statistics", "approximate minimum", ["in" => "List<Float64>"], "Option<Float64>"),
                                op!(278, "Statistics", "approximate maximum", ["in" => "List<Float64>"], "Option<Float64>"),
                            ],
                            "types": [
                                variant("Rava.Statistics.QuantileIssue", &[("PointOutsideUnitInterval", None)]),
                                variant("Rava.Statistics.QuantilePolicy", &[("Linear", None), ("Lower", None), ("Higher", None), ("NearestRank", None)]),
                                variant("Rava.Statistics.VariancePolicy", &[("Population", None), ("Sample", None)]),
                            ],
                        },
                        {
                            "module": "Rava.String",
                            "operations": [
                                op!(117, "String", "utf8 byte count", ["of" => "String"], "Nat"),
                                op!(118, "String", "scalar count", ["of" => "String"], "Nat"),
                                op!(119, "String", "grapheme count", ["of" => "String"], "Nat"),
                                op!(120, "String", "scalar at", ["in" => "String", "at" => "Index"], "Option<String>"),
                                op!(121, "String", "grapheme at", ["in" => "String", "at" => "Index"], "Option<String>"),
                                op!(122, "String", "slice scalars", ["from" => "String", "range" => "Rava.String.ScalarRange"], "Outcome<String,Rava.String.StringRangeIssue>"),
                                op!(123, "String", "slice graphemes", ["from" => "String", "range" => "Rava.String.GraphemeRange"], "Outcome<String,Rava.String.StringRangeIssue>"),
                                op!(124, "String", "scalars", ["of" => "String"], "List<String>"),
                                op!(125, "String", "graphemes", ["of" => "String"], "List<String>"),
                                op!(126, "String", "word segments", ["of" => "String"], "List<String>"),
                                op!(127, "String", "words", ["of" => "String"], "List<String>"),
                                op!(128, "String", "find substring", ["in" => "String", "matching" => "String", "starting" => "Index"], "Outcome<Option<Rava.String.ScalarRange>,Rava.String.StringSearchIssue>"),
                                op!(129, "String", "normalize string", ["from" => "String", "form" => "Rava.String.NormalizationForm"], "String"),
                                op!(130, "String", "uppercase string", ["from" => "String"], "String"),
                                op!(131, "String", "lowercase string", ["from" => "String"], "String"),
                                op!(132, "String", "fold string case", ["from" => "String"], "String"),
                                op!(200, "String", "split string", ["of" => "String", "separator" => "String"], "List<String>"),
                                op!(201, "String", "split string once", ["of" => "String", "separator" => "String"], "Option<Pair<String,String>>"),
                                op!(202, "String", "split lines", ["of" => "String"], "List<String>"),
                                op!(203, "String", "trim whitespace", ["from" => "String"], "String"),
                                op!(204, "String", "trim leading whitespace", ["from" => "String"], "String"),
                                op!(205, "String", "trim trailing whitespace", ["from" => "String"], "String"),
                                op!(206, "String", "remove prefix", ["from" => "String", "prefix" => "String"], "Option<String>"),
                                op!(207, "String", "remove suffix", ["from" => "String", "suffix" => "String"], "Option<String>"),
                                op!(208, "String", "has prefix", ["in" => "String", "prefix" => "String"], "Bool"),
                                op!(209, "String", "has suffix", ["in" => "String", "suffix" => "String"], "Bool"),
                                op!(210, "String", "replace all", ["in" => "String", "matching" => "String", "with" => "String"], "String"),
                                op!(211, "String", "replace first", ["in" => "String", "matching" => "String", "with" => "String"], "String"),
                                op!(212, "String", "join strings", ["in" => "List<String>", "separator" => "String"], "String"),
                                op!(213, "String", "repeat string", ["value" => "String", "times" => "Nat"], "String"),
                                op!(214, "String", "pad start", ["value" => "String", "to" => "Nat", "filler" => "String"], "String"),
                                op!(215, "String", "pad end", ["value" => "String", "to" => "Nat", "filler" => "String"], "String"),
                                op!(216, "String", "reverse graphemes", ["of" => "String"], "String"),
                                op!(217, "String", "equal ignoring case", ["left" => "String", "right" => "String"], "Bool"),
                                op!(218, "String", "find ignoring case", ["in" => "String", "matching" => "String", "starting" => "Index"], "Outcome<Option<Rava.String.ScalarRange>,Rava.String.StringSearchIssue>"),
                                op!(219, "String", "parse integer", ["from" => "String"], "Outcome<Int,Rava.String.IntegerParseIssue>"),
                                op!(220, "String", "parse natural", ["from" => "String"], "Outcome<Nat,Rava.String.NaturalParseIssue>"),
                                op!(221, "String", "parse number", ["from" => "String"], "Outcome<Number,Rava.String.NumberParseIssue>"),
                                op!(222, "String", "render integer", ["value" => "Int", "base" => "Rava.String.NumberBase"], "String"),
                                op!(223, "String", "render natural", ["value" => "Nat", "base" => "Rava.String.NumberBase"], "String"),
                                op!(224, "String", "render fraction", ["value" => "Number"], "String"),
                                op!(225, "String", "render decimal", ["value" => "Number", "places" => "Nat"], "Outcome<String,Rava.String.DecimalRenderingIssue>"),
                                op!(399, "String", "render strings", ["in" => "List<String>"], "String"),
                            ],
                            "types": [
                                variant("Rava.String.DecimalRenderingIssue", &[("NonTerminating", None), ("MorePlacesNeeded", Some("Rava.String.PlacesNeeded"))]),
                                record("Rava.String.GraphemeRange", &[("start", "Index"), ("until", "Index")]),
                                variant("Rava.String.IntegerParseIssue", &[("Unexpected", Some("Rava.String.UnexpectedScalar"))]),
                                variant("Rava.String.NaturalParseIssue", &[("Unexpected", Some("Rava.String.UnexpectedScalar")), ("Negative", None)]),
                                variant("Rava.String.NeedleIssue", &[("EmptyNeedle", None)]),
                                variant("Rava.String.NormalizationForm", &[("NFC", None), ("NFD", None), ("NFKC", None), ("NFKD", None)]),
                                variant("Rava.String.NumberBase", &[("Decimal", None), ("Hexadecimal", None)]),
                                variant("Rava.String.NumberParseIssue", &[("Unexpected", Some("Rava.String.UnexpectedScalar")), ("ZeroDenominator", None)]),
                                record("Rava.String.OutsideStringRange", &[("start", "Index"), ("until", "Index"), ("length", "Nat")]),
                                record("Rava.String.OutsideStringSearch", &[("start", "Index"), ("length", "Nat")]),
                                record("Rava.String.PlacesNeeded", &[("needed", "Nat")]),
                                record("Rava.String.ReversedStringRange", &[("start", "Index"), ("until", "Index")]),
                                record("Rava.String.ScalarRange", &[("start", "Index"), ("until", "Index")]),
                                variant("Rava.String.StringRangeIssue", &[("ReversedRange", Some("Rava.String.ReversedStringRange")), ("OutsideString", Some("Rava.String.OutsideStringRange"))]),
                                variant("Rava.String.StringSearchIssue", &[("SearchStartOutsideString", Some("Rava.String.OutsideStringSearch"))]),
                                record("Rava.String.UnexpectedScalar", &[("at", "Index")]),
                            ],
                        },
                        {
                            "module": "Rava.Text",
                            "operations": [
                                op!(235, "Text", "paragraph strings", ["of" => "Text"], "List<String>"),
                                op!(469, "Text", "join text", ["from" => "List<Text>"], "Text"),
                            ],
                            "types": [],
                        },
                        {
                            "module": "Rava.Work",
                            "operations": [
                                requiring(op!(144, "Work", "send item", ["value" => "I", "to" => "String", "using" => "Rava.Work.Ports<I>", "wait" => "Rava.IO.Wait"], "Outcome<Rava.Work.SendReceipt,Rava.Work.ChannelIssue>"), &["Task"]),
                                requiring(op!(145, "Work", "receive item", ["from" => "String", "using" => "Rava.Work.Ports<I>", "wait" => "Rava.IO.Wait"], "Outcome<Option<I>,Rava.Work.ChannelIssue>"), &["Task"]),
                                requiring(op!(146, "Work", "finish sending", ["on" => "String", "using" => "Rava.Work.Ports<I>"], "Outcome<Unit,Rava.Work.ChannelIssue>"), &["Task"]),
                                requiring(op!(147, "Work", "close ports", ["ports" => "Rava.Work.Ports<I>"], "Rava.Work.PortCloseReceipt"), &["Task"]),
                            ],
                            "types": [
                                variant("Rava.Work.ChannelIssue", &[("InvalidPort", None), ("WrongDirection", None), ("Finished", None), ("NoReceivers", None), ("TooLarge", None), ("InvalidWait", None), ("WouldBlock", None), ("DeadlineExceeded", None), ("Cancelled", None)]),
                                record("Rava.Work.ChannelPlan", &[("name", "String"), ("maximum_items", "Nat"), ("maximum_bytes", "Nat")]),
                                record("Rava.Work.ChannelProgress", &[("name", "String"), ("accepted", "Nat"), ("delivered", "Nat"), ("discarded", "Nat")]),
                                variant("Rava.Work.PlanIssue", &[("InvalidMaximum", None), ("TooManyWorkers", None), ("TooManyChannels", None), ("TooManyBindings", None), ("InvalidName", Some("Index")), ("DuplicateName", Some("Pair<Index,Index>")), ("InvalidCapacity", Some("Index")), ("UnknownPort", Some("Pair<Index,String>")), ("DuplicatePort", Some("Pair<Index,String>")), ("UnconnectedChannel", Some("Index"))]),
                                record("Rava.Work.PortCloseReceipt", &[("finished_senders", "Nat"), ("closed_receivers", "Nat")]),
                                record("Rava.Work.Ports<I>", &[("handle", "Int")]),
                                record("Rava.Work.SendReceipt", &[("sequence", "Nat")]),
                                record("Rava.Work.WorkEvent", &[("sequence", "Nat"), ("worker", "Index"), ("kind", "Rava.Work.WorkEventKind")]),
                                variant("Rava.Work.WorkEventKind", &[("Admitted", None), ("Settled", None), ("CancellationRequested", None), ("CancellationAcknowledged", None), ("Interrupted", None)]),
                                record("Rava.Work.WorkFailure<T,E>", &[("reason", "Rava.Work.WorkStop"), ("progress", "Option<Rava.Work.WorkReport<T,E>>")]),
                                record("Rava.Work.WorkReport<T,E>", &[("workers", "List<Rava.Work.WorkerState<T,E>>"), ("channels", "List<Rava.Work.ChannelProgress>"), ("recent_events", "List<Rava.Work.WorkEvent>"), ("omitted_events", "Nat")]),
                                variant("Rava.Work.WorkStop", &[("InvalidPlan", Some("Rava.Work.PlanIssue")), ("InvalidWait", None), ("AdmissionDenied", None), ("Cancelled", None), ("DeadlineExceeded", None), ("HostInterruption", Some("SafeDiagnostic"))]),
                                variant("Rava.Work.WorkerState<T,E>", &[("Unstarted", None), ("Settled", Some("Outcome<T,E>")), ("Interrupted", Some("SafeDiagnostic"))]),
                            ],
                        },
                    ],
                });
    contract["modules"].as_array_mut().unwrap().push(serde_json::json!({
        "module":"Rava.HttpServer", "operations":[
requiring(op!(444, "HttpServer", "serve", ["on" => "Rava.HttpServer.HttpListener","with" => "C","handling" => "H"], "Outcome<Rava.HttpServer.ServeReport,Rava.HttpServer.ServerIssue>"), &["Network"]),
requiring(op!(445, "HttpServer", "server addresses", ["of" => "Rava.HttpServer.HttpListener"], "Outcome<List<String>,Rava.HttpServer.ServerIssue>"), &["Network"]),
requiring(op!(446, "HttpServer", "accept request", ["on" => "Rava.HttpServer.HttpListener","wait" => "Rava.IO.Wait"], "Outcome<Rava.HttpServer.Acceptance,Rava.HttpServer.ServerIssue>"), &["Network"]),
requiring(op!(447, "HttpServer", "respond", ["to" => "Rava.HttpServer.Reply","with" => "Rava.HttpServer.Response"], "Outcome<Unit,Rava.HttpServer.ServerIssue>"), &["Network"]),
requiring(op!(448, "HttpServer", "discard reply", ["reply" => "Rava.HttpServer.Reply"], "Outcome<Unit,Rava.HttpServer.ServerIssue>"), &["Network"]),
requiring(op!(449, "HttpServer", "stop serving", ["on" => "Rava.HttpServer.HttpListener"], "Outcome<Unit,Rava.HttpServer.ServerIssue>"), &["Network"]),
op!(450, "HttpServer", "routes", ["from" => "List<Rava.HttpServer.Route<N>>"], "Outcome<Rava.HttpServer.RouteTable<N>,Rava.HttpServer.ServerIssue>"),
op!(451, "HttpServer", "route", ["of" => "Rava.HttpServer.Request","in" => "Rava.HttpServer.RouteTable<N>"], "Outcome<Rava.HttpServer.Routed<N>,Rava.HttpServer.ServerIssue>"),
op!(452, "HttpServer", "text response", ["content" => "String","status" => "Nat"], "Rava.HttpServer.Response"),
op!(453, "HttpServer", "bytes response", ["content" => "Bytes","status" => "Nat","media" => "String"], "Outcome<Rava.HttpServer.Response,Rava.HttpServer.ServerIssue>"),
op!(454, "HttpServer", "empty response", ["status" => "Nat"], "Rava.HttpServer.Response"),
op!(455, "HttpServer", "header values", ["named" => "Rava.Http.HeaderName","in" => "Rava.HttpServer.Request"], "List<Bytes>"),
op!(456, "HttpServer", "query values", ["named" => "String","in" => "Rava.HttpServer.Request"], "List<String>"),
op!(457, "HttpServer", "text body", ["of" => "Rava.HttpServer.Request"], "Outcome<String,Rava.HttpServer.ServerIssue>"),
requiring(op!(458, "HttpServer", "request stopped", ["context" => "Rava.HttpServer.RequestContext"], "Bool"), &["Network"])],"types":[
variant("Rava.HttpServer.Acceptance", &[("Arrived",Some("Rava.HttpServer.Arrival")),("Idle",None),("Stopped",None)]),
record("Rava.HttpServer.Arrival", &[("request","Rava.HttpServer.Request"),("reply","Rava.HttpServer.Reply")]),
{"kind": "opaque", "name": "Rava.HttpServer.HttpListener", "binding": "KernelHttpListener"},
record("Rava.HttpServer.Parameter", &[("name","String"),("value","String")]),
record("Rava.HttpServer.Reply", &[("handle","Int")]),
record("Rava.HttpServer.Request", &[("method","Rava.HttpClient.Method"),("path","String"),("query","List<Rava.HttpServer.Parameter>"),("headers","List<Rava.HttpClient.ReceivedHeader>"),("body","Bytes"),("peer","String"),("context","Rava.HttpServer.RequestContext")]),
record("Rava.HttpServer.RequestContext", &[("handle","Int")]),
record("Rava.HttpServer.Response", &[("status","Nat"),("headers","List<Rava.Http.Header>"),("body","Bytes"),("compress","Bool")]),
record("Rava.HttpServer.Route<N>", &[("method","Rava.HttpClient.Method"),("path","String"),("name","N")]),
record("Rava.HttpServer.RouteMatch<N>", &[("name","N"),("parameters","List<Rava.HttpServer.Parameter>")]),
record("Rava.HttpServer.RouteTable<N>", &[("entries","List<Rava.HttpServer.Route<N>>")]),
variant("Rava.HttpServer.Routed<N>", &[("Matched",Some("Rava.HttpServer.RouteMatch<N>")),("Respond",Some("Rava.HttpServer.Response"))]),
record("Rava.HttpServer.ServeReport", &[("accepted","Nat"),("served","Nat"),("successful","Nat"),("redirections","Nat"),("client_errors","Nat"),("server_errors","Nat"),("handler_faults","Nat"),("cancellations","Nat"),("refused","Nat"),("longest_nanoseconds","Nat"),("reason","Rava.HttpServer.StopReason")]),
variant("Rava.HttpServer.ServerIssue", &[("Denied",None),("AddressNotGranted",None),("AddressInUse",None),("InvalidTls",None),("Unavailable",None),("Busy",None),("InvalidRequest",None),("InvalidResponse",None),("RequestTooLarge",None),("ResponseTooLarge",None),("HeadersTooLarge",None),("ReservedHeader",None),("BodyNotAllowed",None),("InvalidRoutes",None),("UnsupportedWait",None),("DeadlineExceeded",None),("Cancelled",None)]),
variant("Rava.HttpServer.StopReason", &[("Requested",None),("MaximumRequests",None),("Revoked",None),("Signal",None),("Unavailable",None)])]
    }));
    {
        let module = contract["modules"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|m| m["module"] == "Rava.HttpClient")
            .unwrap();
        module["operations"].as_array_mut().unwrap().extend([op!(459, "HttpClient", "cookie jar", ["limits" => "Rava.HttpClient.CookieLimits"], "Outcome<Rava.HttpClient.CookieJar,Rava.HttpClient.CookieJarIssue>"),
op!(460, "HttpClient", "cookie jar bytes", ["of" => "Rava.HttpClient.CookieJar"], "Bytes"),
op!(461, "HttpClient", "read cookie jar", ["from" => "Bytes"], "Outcome<Rava.HttpClient.CookieJar,Rava.HttpClient.CookieJarIssue>"),
op!(462, "HttpClient", "merge cookie jars", ["left" => "Rava.HttpClient.CookieJar", "right" => "Rava.HttpClient.CookieJar"], "Rava.HttpClient.CookieJar"),
requiring(op!(463, "HttpClient", "send exchange", ["request" => "Rava.HttpClient.Request", "options" => "Rava.HttpClient.ExchangeOptions", "using" => "Rava.HttpClient.HttpGrant", "wait" => "Rava.IO.Wait"], "Outcome<Rava.HttpClient.Exchange,Rava.Failure.Failure<Rava.HttpClient.ExchangeIssue,Rava.HttpClient.Exchange>>"), &["Network"])]);
        module["types"].as_array_mut().unwrap().extend([
            record(
                "Rava.HttpClient.CookieLimits",
                &[
                    ("cookies", "Nat"),
                    ("per_domain", "Nat"),
                    ("cookie_bytes", "Nat"),
                    ("jar_bytes", "Nat"),
                ],
            ),
            record("Rava.HttpClient.CookieJar", &[("storage", "Bytes")]),
            record(
                "Rava.HttpClient.CookieContext",
                &[("site", "Rava.Url.Url"), ("navigation", "Bool")],
            ),
            record(
                "Rava.HttpClient.ExchangeOptions",
                &[
                    ("follow_redirects", "Bool"),
                    ("maximum_hops", "Nat"),
                    ("maximum_bytes", "Nat"),
                    ("allow_downgrade", "Bool"),
                    ("cross_origin_headers", "List<Rava.Http.HeaderName>"),
                    ("cookies", "Option<Rava.HttpClient.CookieJar>"),
                    ("cookie_context", "Option<Rava.HttpClient.CookieContext>"),
                    ("decompress", "Bool"),
                ],
            ),
            record(
                "Rava.HttpClient.WireMetadata",
                &[
                    ("content_encoding", "List<Bytes>"),
                    ("content_length", "Option<Nat>"),
                    ("encoded_bytes", "Nat"),
                    ("decoded", "Bool"),
                ],
            ),
            record(
                "Rava.HttpClient.RedirectHop",
                &[
                    ("status", "Nat"),
                    ("from", "String"),
                    ("destination", "String"),
                    ("wire", "Rava.HttpClient.WireMetadata"),
                ],
            ),
            record(
                "Rava.HttpClient.Exchange",
                &[
                    ("response", "Option<Rava.HttpClient.Response>"),
                    ("wire", "Rava.HttpClient.WireMetadata"),
                    ("hops", "List<Rava.HttpClient.RedirectHop>"),
                    ("cookies", "Option<Rava.HttpClient.CookieJar>"),
                    ("ignored_cookies", "Nat"),
                    ("evicted_cookies", "Nat"),
                    ("received_bytes", "Nat"),
                    ("commitment", "Rava.HttpClient.Commitment"),
                ],
            ),
            variant(
                "Rava.HttpClient.CookieJarIssue",
                &[("InvalidLimits", None), ("InvalidData", None)],
            ),
            variant(
                "Rava.HttpClient.ExchangeIssue",
                &[
                    ("Transport", Some("Rava.HttpClient.HttpIssue")),
                    ("InvalidOptions", None),
                    ("MissingLocation", None),
                    ("InvalidLocation", None),
                    ("RedirectLoop", None),
                    ("HopLimit", None),
                    ("DowngradeRefused", None),
                    ("ByteLimit", None),
                ],
            ),
        ]);
        module["types"]
            .as_array_mut()
            .unwrap()
            .sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    }
    {
        let module = contract["modules"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|m| m["module"] == "Rava.HttpServer")
            .unwrap();
        module["operations"].as_array_mut().unwrap().extend([op!(464, "HttpServer", "request id", ["of" => "Rava.HttpServer.Request"], "Nat"),
requiring(op!(465, "HttpServer", "request remaining", ["context" => "Rava.HttpServer.RequestContext"], "Duration"), &["Network"]),
requiring(op!(466, "HttpServer", "narrow listener to addresses", ["addresses" => "List<String>", "from" => "Rava.HttpServer.HttpListener"], "Outcome<Rava.HttpServer.HttpListener,Rava.HttpServer.ServerIssue>"), &["Network"]),
requiring(op!(467, "HttpServer", "narrow listener to peers", ["peers" => "List<String>", "from" => "Rava.HttpServer.HttpListener"], "Outcome<Rava.HttpServer.HttpListener,Rava.HttpServer.ServerIssue>"), &["Network"]),
requiring(op!(468, "HttpServer", "limit listener", ["limit" => "Rava.HttpServer.ServerLimit", "to" => "Nat", "from" => "Rava.HttpServer.HttpListener"], "Outcome<Rava.HttpServer.HttpListener,Rava.HttpServer.ServerIssue>"), &["Network"])]);
        module["types"].as_array_mut().unwrap().extend([variant(
            "Rava.HttpServer.ServerLimit",
            &[
                ("Workers", None),
                ("Connections", None),
                ("PendingRequests", None),
                ("RequestBytes", None),
                ("ResponseBytes", None),
                ("HeaderBytes", None),
                ("InFlightBytes", None),
                ("HeaderFields", None),
                ("H2Streams", None),
                ("HeaderTimeoutSeconds", None),
                ("BodyTimeoutSeconds", None),
                ("RequestTimeoutSeconds", None),
                ("IdleTimeoutSeconds", None),
                ("DrainSeconds", None),
                ("Requests", None),
            ],
        )]);
        module["types"]
            .as_array_mut()
            .unwrap()
            .sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    }
    contract["modules"].as_array_mut().unwrap().push(serde_json::json!({
        "module": "Rava.Summary", "types": [], "operations": [requiring(op!(471, "Summary", "summarize", ["from" => "Text", "using" => "TextProvider", "style" => "SummaryStyle", "length" => "SummaryLength", "focus" => "String"], "Outcome<Summary,TextServiceIssue>"), &["Network"])]
    }));
    contract["modules"]
        .as_array_mut()
        .unwrap()
        .sort_by(|a, b| a["module"].as_str().cmp(&b["module"].as_str()));
    contract
}
