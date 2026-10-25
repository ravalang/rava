//! Borrowed interface records: identical JSON shapes without intermediate Values.
use super::*;
use crate::standard_intrinsics::Calls;
use rava_source::identity::{InlineType, SymbolKey, SymbolKind};
use serde::{
    Serialize, Serializer,
    ser::{SerializeMap, SerializeSeq},
};

pub(super) struct List<'a, T, F> {
    pub items: &'a [T],
    pub view: F,
}
impl<'a, T, F, U: Serialize> Serialize for List<'a, T, F>
where
    F: Fn(&'a T) -> U,
{
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.items.len()))?;
        for item in self.items {
            seq.serialize_element(&(self.view)(item))?;
        }
        seq.end()
    }
}

/// Effect lists are small. Selection sorts borrowed elements without a buffer;
/// the comparison ceiling also bounds malformed or directly constructed ASTs.
pub(super) struct Sorted<'a>(pub(super) &'a [String]);
impl Serialize for Sorted<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.0.len().saturating_mul(self.0.len()) > 65_536 {
            return Err(serde::ser::Error::custom("interface ordering work limit"));
        }
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        let mut previous = None;
        for _ in self.0 {
            let next = self
                .0
                .iter()
                .enumerate()
                .filter(|(i, v)| previous.is_none_or(|(p, s)| (v.as_str(), *i) > (s, p)))
                .min_by(|(a, x), (b, y)| x.cmp(y).then(a.cmp(b)))
                .expect("remaining sorted element");
            seq.serialize_element(next.1)?;
            previous = Some((next.0, next.1.as_str()));
        }
        seq.end()
    }
}

#[derive(Clone, Copy)]
pub(super) enum Key<'a> {
    Existing(&'a SymbolKey),
    Vocabulary {
        owner: &'a ModuleIdentity,
        kind: SymbolKind,
        name: &'a str,
    },
}
impl Serialize for Key<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Existing(key) => key.serialize(serializer),
            Self::Vocabulary { owner, kind, name } => {
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry("module", owner)?;
                map.serialize_entry("kind", kind)?;
                map.serialize_entry("name", &[*name])?;
                map.end()
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Type<'a> {
    pub ty: &'a ast::Type,
    pub calls: &'a Calls,
    pub generics: &'a [ast::TypeParameter],
}
struct Name<'a> {
    name: &'a str,
    calls: &'a Calls,
    generics: &'a [ast::TypeParameter],
}
impl Serialize for Name<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.generics.iter().any(|g| g.name == self.name) {
            return self.name.serialize(serializer);
        }
        if let Some(origin) = self.calls.declarations.get(self.name) {
            return origin.key.serialize(serializer);
        }
        if let Some(rule) = self.name.strip_prefix("$Validated:")
            && let Some(key) = self
                .calls
                .linked_symbols
                .as_ref()
                .and_then(|symbols| symbols.key(rule))
                .filter(|key| key.kind == SymbolKind::Rule)
        {
            let mut map = serializer.serialize_map(Some(1))?;
            map.serialize_entry("validated_by", key)?;
            return map.end();
        }
        self.name.serialize(serializer)
    }
}
#[derive(Serialize)]
struct Parameter<'a> {
    label: &'a str,
    #[serde(rename = "type")]
    ty: Type<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    default: Option<super::defaults::Literal<'a>>,
}
#[derive(Serialize)]
struct Field<'a> {
    name: &'a str,
    #[serde(rename = "type")]
    ty: Type<'a>,
}
#[derive(Serialize)]
struct Case<'a> {
    name: &'a str,
    payload: Option<Type<'a>>,
}
impl<'a> Serialize for Type<'a> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let child = |ty: &'a ast::Type| Type { ty, ..*self };
        let name = |name| Name {
            name,
            calls: self.calls,
            generics: self.generics,
        };
        match self.ty {
            ast::Type::Named(n) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("name", &name(&n.name))?;
                map.end()
            }
            ast::Type::Applied(a) => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("name", &name(&a.name))?;
                map.serialize_entry(
                    "arguments",
                    &List {
                        items: &a.arguments,
                        view: child,
                    },
                )?;
                map.end()
            }
            ast::Type::Function(f) => {
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry(
                    "function",
                    &List {
                        items: &f.parameters,
                        view: |(label, ty): &'a (String, ast::Type)| Parameter {
                            label,
                            ty: child(ty),
                            default: None,
                        },
                    },
                )?;
                map.serialize_entry("result", &child(&f.result))?;
                map.serialize_entry("effects", &Sorted(&f.effects))?;
                map.end()
            }
            ast::Type::Int => serializer.serialize_str("Int"),
            ast::Type::String => serializer.serialize_str("String"),
            ast::Type::Number => serializer.serialize_str("Number"),
            ast::Type::Bool => serializer.serialize_str("Bool"),
            ast::Type::Unit => serializer.serialize_str("Unit"),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Shape<'a> {
    Record(&'a ast::RecordDeclaration),
    Variant(&'a ast::VariantDeclaration),
    Alias(&'a ast::AliasDeclaration),
    Function(&'a ast::Function),
    Rule {
        subject: &'a InlineType,
        fingerprint: &'a str,
    },
    Noun(&'a ast::NounDeclaration),
    Members {
        declaration: &'a ast::MembersDeclaration,
        function: Option<&'a SymbolKey>,
    },
}
#[derive(Clone, Copy)]
pub(super) struct Row<'a> {
    pub key: Key<'a>,
    pub shape: Shape<'a>,
    pub calls: &'a Calls,
    pub origin: Option<&'a ModuleOrigin>,
}
impl<'a> Row<'a> {
    pub(super) fn types(&self, mut visit: impl FnMut(Type<'a>)) {
        let mut emit = |ty, generics| {
            visit(Type {
                ty,
                generics,
                calls: self.calls,
            })
        };
        match self.shape {
            Shape::Record(r) => {
                for f in &r.fields {
                    emit(&f.ty, &r.generics);
                }
            }
            Shape::Variant(v) => {
                for c in &v.cases {
                    if let Some(t) = &c.payload {
                        emit(t, &v.generics);
                    }
                }
            }
            Shape::Alias(a) => emit(&a.target, &[]),
            Shape::Function(f) => {
                for p in &f.parameters {
                    emit(&p.ty, &f.generics);
                }
                emit(&f.result, &f.generics);
            }
            Shape::Noun(n) => emit(&n.ty, &[]),
            Shape::Members { declaration, .. } => emit(&declaration.ty, &[]),
            Shape::Rule { .. } => {}
        }
    }
}
struct Constraint<'a>(&'a ast::TypeConstraint);
impl Serialize for Constraint<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&format_args!(
            "{}:{}",
            self.0.name,
            if self.0.order { "order" } else { "equality" }
        ))
    }
}
pub(super) struct Constraints<'a>(pub(super) &'a [ast::TypeConstraint]);
impl Serialize for Constraints<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.0.len().saturating_mul(self.0.len()) > 65_536 {
            return Err(serde::ser::Error::custom("interface ordering work limit"));
        }
        fn cmp(a: &ast::TypeConstraint, b: &ast::TypeConstraint) -> std::cmp::Ordering {
            let suffix = |order| if order { ":order" } else { ":equality" };
            a.name
                .bytes()
                .chain(suffix(a.order).bytes())
                .cmp(b.name.bytes().chain(suffix(b.order).bytes()))
        }
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        let mut previous: Option<usize> = None;
        for _ in self.0 {
            let (i, c) = self
                .0
                .iter()
                .enumerate()
                .filter(|(i, c)| {
                    previous.is_none_or(|p| cmp(c, &self.0[p]).then(i.cmp(&p)).is_gt())
                })
                .min_by(|(i, a), (j, b)| cmp(a, b).then(i.cmp(j)))
                .expect("remaining sorted constraint");
            seq.serialize_element(&Constraint(c))?;
            previous = Some(i);
        }
        seq.end()
    }
}
#[derive(Serialize)]
struct Origin<'a> {
    kind: &'static str,
    bundle_digest: &'a str,
    domain: &'a str,
    source_digest: &'a str,
}
pub(super) struct ShapeView<'a>(pub(super) Row<'a>);
impl<'a> Serialize for ShapeView<'a> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let row = self.0;
        let ty = |ty, generics| Type {
            ty,
            calls: row.calls,
            generics,
        };
        let mut map = serializer.serialize_map(None)?;
        match row.shape {
            Shape::Record(r) => {
                map.serialize_entry("kind", "record")?;
                map.serialize_entry("identity", &row.key)?;
                map.serialize_entry(
                    "generics",
                    &List {
                        items: &r.generics,
                        view: |g: &'a ast::TypeParameter| &g.name,
                    },
                )?;
                map.serialize_entry(
                    "fields",
                    &List {
                        items: &r.fields,
                        view: |f: &'a ast::RecordField| Field {
                            name: &f.name,
                            ty: ty(&f.ty, &r.generics),
                        },
                    },
                )?;
            }
            Shape::Variant(v) => {
                map.serialize_entry("kind", "variant")?;
                map.serialize_entry("identity", &row.key)?;
                map.serialize_entry(
                    "generics",
                    &List {
                        items: &v.generics,
                        view: |g: &'a ast::TypeParameter| &g.name,
                    },
                )?;
                map.serialize_entry(
                    "cases",
                    &List {
                        items: &v.cases,
                        view: |c: &'a ast::VariantCase| Case {
                            name: &c.name,
                            payload: c.payload.as_ref().map(|t| ty(t, &v.generics)),
                        },
                    },
                )?;
            }
            Shape::Alias(a) => {
                map.serialize_entry("kind", "alias")?;
                map.serialize_entry("identity", &row.key)?;
                map.serialize_entry("target", &ty(&a.target, &[]))?;
            }
            Shape::Function(f) => {
                map.serialize_entry("kind", "function")?;
                map.serialize_entry("identity", &row.key)?;
                map.serialize_entry(
                    "generics",
                    &List {
                        items: &f.generics,
                        view: |g: &'a ast::TypeParameter| &g.name,
                    },
                )?;
                map.serialize_entry(
                    "parameters",
                    &List {
                        items: &f.parameters,
                        view: |p: &'a ast::Parameter| Parameter {
                            label: &p.label,
                            ty: ty(&p.ty, &f.generics),
                            default: p.default.as_ref().map(|value| super::defaults::Literal {
                                value,
                                calls: Some(row.calls),
                            }),
                        },
                    },
                )?;
                map.serialize_entry("result", &ty(&f.result, &f.generics))?;
                map.serialize_entry("effects", &Sorted(&f.effects))?;
                map.serialize_entry("constraints", &Constraints(&f.constraints))?;
            }
            Shape::Rule {
                subject,
                fingerprint,
            } => {
                map.serialize_entry("kind", "rule")?;
                map.serialize_entry("identity", &row.key)?;
                map.serialize_entry("effects", &[] as &[&str])?;
                map.serialize_entry("subject", subject)?;
                map.serialize_entry("fingerprint", fingerprint)?;
            }
            Shape::Noun(n) => {
                map.serialize_entry("kind", "noun")?;
                map.serialize_entry("name", &n.name)?;
                map.serialize_entry("type", &ty(&n.ty, &[]))?;
            }
            Shape::Members {
                declaration: m,
                function,
            } => {
                map.serialize_entry("kind", "members")?;
                map.serialize_entry("name", &m.name)?;
                map.serialize_entry("type", &ty(&m.ty, &[]))?;
                match &m.selector {
                    ast::MembersSelector::Function(_) => {
                        map.serialize_entry("function", &function)?
                    }
                    ast::MembersSelector::Field(name) => map.serialize_entry("field", name)?,
                }
            }
        }
        if let Some(ModuleOrigin::Standard {
            bundle_digest,
            domain,
            source_digest,
        }) = row.origin
        {
            map.serialize_entry(
                "origin",
                &Origin {
                    kind: "standard",
                    bundle_digest,
                    domain,
                    source_digest,
                },
            )?;
        }
        map.end()
    }
}
impl Serialize for Row<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry("identity", &self.key)?;
        map.serialize_entry("shape", &ShapeView(*self))?;
        map.end()
    }
}
#[derive(Serialize)]
pub(super) struct Interface<'a> {
    pub version: usize,
    pub module: &'a ModuleIdentity,
    pub declarations: Rows<'a>,
    pub reachable_layouts: Rows<'a>,
    pub concepts: Concepts<'a>,
}

pub(super) struct Rows<'a>(pub &'a [(Vec<u8>, Row<'a>)]);
impl<'a> Serialize for Rows<'a> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        List {
            items: self.0,
            view: |(_, row): &'a (Vec<u8>, Row<'a>)| row,
        }
        .serialize(serializer)
    }
}
pub(super) struct Concepts<'a>(
    pub &'a [&'a crate::elaboration::interface_concepts::InterfaceConcept],
);
impl<'a> Serialize for Concepts<'a> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        List {
            items: self.0,
            view: |c: &'a &'a crate::elaboration::interface_concepts::InterfaceConcept| &c.value,
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    #[test]
    fn borrowed_function_view_preserves_labels_constraint_order_and_generic_shadowing() {
        let source = SourceStore::default()
            .add(
                "view.rava",
                b"def identity with any Item(from item of Item) ret Item =\n  return item\n",
                SourceLimit::default(),
            )
            .unwrap();
        let mut module = ast::parse(&source).unwrap();
        let function = &mut module.functions[0];
        function.constraints = vec![
            ast::TypeConstraint {
                name: "a".into(),
                order: true,
                span: function.span,
            },
            ast::TypeConstraint {
                name: "a b".into(),
                order: false,
                span: function.span,
            },
        ];
        let owner = ModuleIdentity::Local {
            instance: "1".repeat(64),
            domain: "Model".into(),
        };
        let key = SymbolKey {
            module: owner,
            kind: SymbolKind::Function,
            name: vec!["identity".into()],
        };
        let mut calls = Calls::default();
        calls.declarations.insert(
            "Item".into(),
            crate::standard_intrinsics::DeclarationOrigin {
                key: key.clone(),
                public: true,
            },
        );
        let row = Row {
            key: Key::Existing(&key),
            shape: Shape::Function(function),
            calls: &calls,
            origin: None,
        };
        let value = serde_json::to_value(row).unwrap();
        assert_eq!(
            value,
            json!({"identity":key,"shape":{"kind":"function","identity":key,"generics":["Item"],"parameters":[{"label":"from","type":{"name":"Item"}}],"result":{"name":"Item"},"effects":[],"constraints":["a b:equality","a:order"]}})
        );
        let measured =
            super::super::admission::measure(&row, super::super::admission::MAXIMUM).unwrap();
        assert_eq!(
            measured.canonical,
            rava_source::canonical::encode(&value, 100_000)
                .unwrap()
                .len()
        );
    }
    #[test]
    fn borrowed_sorted_effects_retain_duplicates_and_order() {
        let effects = ["Time".into(), "Network".into(), "Time".into()];
        assert_eq!(
            serde_json::to_value(Sorted(&effects)).unwrap(),
            json!(["Network", "Time", "Time"])
        );
    }
}
