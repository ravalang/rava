use super::*;
use rava_source::identity::{ModuleIdentity, SymbolKey, SymbolKind};
// Instantiate the production layout table for kernel-level failure injection.
pub(crate) struct Schemas {
    pub(crate) ids: std::collections::BTreeMap<String, u32>,
    record: u32,
    variant: u32,
}
impl Schemas {
    pub(crate) fn new() -> Self {
        Self {
            ids: Default::default(),
            record: RECORD_KIND_BASE,
            variant: VARIANT_KIND_BASE,
        }
    }
    fn spelling(p: &rava_core::resources::Pattern) -> String {
        if p.arguments.is_empty() {
            p.name.clone()
        } else {
            format!(
                "{}<{}>",
                p.name,
                p.arguments
                    .iter()
                    .map(Self::spelling)
                    .collect::<Vec<_>>()
                    .join(",")
            )
        }
    }
    pub(crate) fn add(&mut self, r: &mut Runtime, text: &str) -> u32 {
        use rava_core::resources::Pattern as Type;
        let p = Type::try_parse(text).unwrap();
        let text = Self::spelling(&p);
        if let Some(kind) = self.ids.get(&text) {
            return *kind;
        }
        if let Some(kind) = match p.name.as_str() {
            "Int" => Some(0),
            "Bool" => Some(1),
            "Unit" => Some(2),
            "Number" => Some(3),
            "String" => Some(4),
            _ => None,
        } {
            return kind;
        }
        let args: Vec<_> = p.arguments.iter().map(Self::spelling).collect();
        let carrier = rava_core::standard::CARRIERS
            .iter()
            .find(|c| c.public == p.name);
        let table: serde_json::Value =
            serde_json::from_str(include_str!("../../../stdlib/bridge-signatures.json")).unwrap();
        let layout = table["modules"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|m| m["types"].as_array().unwrap())
            .find(|l| l["name"] == p.name);
        let mut fields: Vec<(String, String)> = Vec::new();
        let mut cases: Vec<(String, Option<String>)> = Vec::new();
        let role = if let Some(c) = carrier {
            fields = c
                .fields
                .iter()
                .map(|(n, t)| (n.to_string(), t.to_string()))
                .collect();
            c.role
        } else if let Some(l) = layout {
            if l["kind"] == "record" {
                fields = l["fields"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|f| {
                        (
                            f["name"].as_str().unwrap().into(),
                            f["type"].as_str().unwrap().into(),
                        )
                    })
                    .collect();
            } else {
                cases = l["cases"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|c| {
                        (
                            c["name"].as_str().unwrap().into(),
                            c["payload"].as_str().map(str::to_owned),
                        )
                    })
                    .collect();
            }
            0
        } else {
            match p.name.as_str() {
                "Float64" => {
                    fields = vec![("_storage".into(), "Int".into())];
                    33
                }
                "Nat" | "Index" => {
                    fields = vec![(
                        "value".into(),
                        if p.name == "Nat" {
                            "Int".into()
                        } else {
                            "Nat".into()
                        },
                    )];
                    if p.name == "Nat" { 6 } else { 7 }
                }
                "Option" => {
                    cases = vec![
                        ("Present".into(), Some(args[0].clone())),
                        ("Absent".into(), None),
                    ];
                    1
                }
                "Outcome" => {
                    cases = vec![
                        ("Perfect".into(), Some(args[0].clone())),
                        ("Imperfect".into(), Some(args[1].clone())),
                    ];
                    2
                }
                "Pair" => {
                    fields = vec![
                        ("left".into(), args[0].clone()),
                        ("right".into(), args[1].clone()),
                    ];
                    3
                }
                "List" => {
                    cases = vec![
                        ("Empty".into(), None),
                        ("Cons".into(), Some(format!("Pair<{},{}>", args[0], text))),
                    ];
                    4
                }
                "Dictionary" => {
                    fields = vec![(
                        "entries".into(),
                        format!("List<Pair<{},{}>>", args[0], args[1]),
                    )];
                    10
                }
                _ => {
                    let shape = rava_core::resources::shape(&p.name).expect("Core fixture shape");
                    assert!(shape.generics.is_empty());
                    if shape.kind == "variant" {
                        cases = shape
                            .fields
                            .iter()
                            .map(|(n, t)| (n.to_string(), (!t.is_empty()).then(|| t.to_string())))
                            .collect();
                        35
                    } else {
                        fields = shape
                            .fields
                            .iter()
                            .map(|(n, t)| (n.to_string(), t.to_string()))
                            .collect();
                        if shape.kind == "opaque" { 33 } else { 34 }
                    }
                }
            }
        };
        let variant = !cases.is_empty();
        let kind = if variant {
            let k = self.variant;
            self.variant += 1;
            k
        } else {
            let k = self.record;
            self.record += 1;
            k
        };
        self.ids.insert(text.clone(), kind);
        if variant {
            r.variant_schema_begin(kind, cases.len()).unwrap();
        } else {
            r.schema_begin(kind, fields.len()).unwrap();
        }
        let name = carrier
            .map(|c| c.kernel)
            .unwrap_or_else(|| p.name.rsplit('.').next().unwrap());
        let fixture_name = if p.name == "Float64" {
            "Float64".to_string()
        } else {
            format!("PatternFixture{kind}")
        };
        for c in fixture_name.chars() {
            if variant {
                r.variant_schema_name(kind, None, c as u32).unwrap();
            } else {
                r.schema_name(kind, None, c as u32).unwrap();
            }
        }
        r.type_role(kind, u32::from(role)).unwrap();
        for c in text.chars() {
            r.type_label(kind, c as u32).unwrap();
        }
        if let Some((domain, _)) = p.name.rsplit_once('.') {
            r.type_nominal(
                kind,
                rava_core::NominalIdentity {
                    declaration: SymbolKey {
                        module: ModuleIdentity::Standard {
                            bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                            domain: domain.into(),
                        },
                        kind: if carrier.is_some() {
                            SymbolKind::Builtin
                        } else if variant {
                            SymbolKind::Variant
                        } else {
                            SymbolKind::Record
                        },
                        name: vec![name.into()],
                    },
                    arguments: vec![],
                    public: carrier.is_none(),
                },
            )
            .unwrap();
        }
        if p.name == "Float64" {
            let declaration = SymbolKey {
                module: ModuleIdentity::Core {
                    catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
                },
                kind: SymbolKind::Builtin,
                name: vec!["Float64".into()],
            };
            r.type_nominal(
                kind,
                rava_core::NominalIdentity {
                    declaration: declaration.clone(),
                    arguments: vec![],
                    public: false,
                },
            )
            .unwrap();
            r.type_form(
                kind,
                rava_source::identity::InlineType::Named {
                    declaration,
                    arguments: vec![],
                    opaque: true,
                },
                None,
            )
            .unwrap();
        }
        for (i, (name, ty)) in fields.iter().enumerate() {
            let ty = self.add(r, ty);
            r.schema_field(kind, i, ty).unwrap();
            for c in name.chars() {
                r.schema_name(kind, Some(i), c as u32).unwrap();
            }
        }
        for (i, (name, ty)) in cases.iter().enumerate() {
            let ty = ty.as_ref().map_or(NO_PAYLOAD, |t| self.add(r, t));
            r.variant_schema_case(kind, i, ty).unwrap();
            for c in name.chars() {
                r.variant_schema_name(kind, Some(i), c as u32).unwrap();
            }
        }
        kind
    }
}
