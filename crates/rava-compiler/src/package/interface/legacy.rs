//! Version-two interface projection with admission before each owned tree.
use super::admission::Budget;
use super::*;
use crate::{elaboration::interface_concepts::InterfaceConcept, standard_intrinsics::Calls};
use serde::{Serialize, Serializer, ser::SerializeMap};
use std::mem::size_of;

#[derive(Clone, Copy)]
struct Type<'a>(&'a ast::Type);
impl Serialize for Type<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        // Empty Calls retains the historical textual names in version two.
        views::Type {
            ty: self.0,
            calls: &Calls::default(),
            generics: &[],
        }
        .serialize(s)
    }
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
#[derive(Serialize)]
struct Parameter<'a> {
    label: &'a str,
    #[serde(rename = "type")]
    ty: Type<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    default: Option<super::defaults::Literal<'a>>,
}
#[derive(Clone, Copy)]
enum Shape<'a> {
    Record(&'a ast::RecordDeclaration),
    Variant(&'a ast::VariantDeclaration),
    Alias(&'a ast::AliasDeclaration),
    Function(&'a ast::Function),
    Rule(&'a ast::RuleDeclaration),
    Noun(&'a ast::NounDeclaration),
    Members(&'a ast::MembersDeclaration),
}
struct Row<'a> {
    shape: Shape<'a>,
    identity: bool,
    program: &'a rava_core::VerifiedProgram,
    origin: Option<&'a ModuleOrigin>,
}
impl<'a> Serialize for Row<'a> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use views::List;
        let mut m = s.serialize_map(None)?;
        match self.shape {
            Shape::Record(r) => {
                m.serialize_entry("kind", "record")?;
                if self.identity {
                    m.serialize_entry("identity", &r.name)?;
                }
                m.serialize_entry(
                    "generics",
                    &List {
                        items: &r.generics,
                        view: |g: &'a ast::TypeParameter| &g.name,
                    },
                )?;
                m.serialize_entry(
                    "fields",
                    &List {
                        items: &r.fields,
                        view: |f: &'a ast::RecordField| Field {
                            name: &f.name,
                            ty: Type(&f.ty),
                        },
                    },
                )?;
            }
            Shape::Variant(v) => {
                m.serialize_entry("kind", "variant")?;
                if self.identity {
                    m.serialize_entry("identity", &v.name)?;
                }
                m.serialize_entry(
                    "generics",
                    &List {
                        items: &v.generics,
                        view: |g: &'a ast::TypeParameter| &g.name,
                    },
                )?;
                m.serialize_entry(
                    "cases",
                    &List {
                        items: &v.cases,
                        view: |c: &'a ast::VariantCase| Case {
                            name: &c.name,
                            payload: c.payload.as_ref().map(Type),
                        },
                    },
                )?;
            }
            Shape::Alias(a) => {
                m.serialize_entry("kind", "alias")?;
                if self.identity {
                    m.serialize_entry("identity", &a.name)?;
                }
                m.serialize_entry("target", &Type(&a.target))?;
            }
            Shape::Function(f) => {
                m.serialize_entry("kind", "function")?;
                m.serialize_entry("identity", &f.name)?;
                m.serialize_entry(
                    "generics",
                    &List {
                        items: &f.generics,
                        view: |g: &'a ast::TypeParameter| &g.name,
                    },
                )?;
                m.serialize_entry(
                    "parameters",
                    &List {
                        items: &f.parameters,
                        view: |p: &'a ast::Parameter| Parameter {
                            label: &p.label,
                            ty: Type(&p.ty),
                            default: p
                                .default
                                .as_ref()
                                .map(|value| super::defaults::Literal { value, calls: None }),
                        },
                    },
                )?;
                m.serialize_entry("result", &Type(&f.result))?;
                m.serialize_entry("effects", &views::Sorted(&f.effects))?;
                m.serialize_entry("constraints", &views::Constraints(&f.constraints))?;
            }
            Shape::Rule(r) => {
                m.serialize_entry("kind", "rule")?;
                m.serialize_entry("identity", &r.name)?;
                m.serialize_entry("effects", &[] as &[&str])?;
                let e = self
                    .program
                    .explanations()
                    .iter()
                    .find(|e| e.name == r.name && e.fingerprint.is_some());
                m.serialize_entry("subject", &e.map(|e| &e.input_type))?;
                m.serialize_entry("fingerprint", &e.and_then(|e| e.fingerprint.as_ref()))?;
            }
            Shape::Noun(n) => {
                m.serialize_entry("kind", "noun")?;
                m.serialize_entry("name", &n.name)?;
                m.serialize_entry("type", &Type(&n.ty))?;
            }
            Shape::Members(n) => {
                m.serialize_entry("kind", "members")?;
                m.serialize_entry("name", &n.name)?;
                m.serialize_entry("type", &Type(&n.ty))?;
                match &n.selector {
                    ast::MembersSelector::Function(name) => m.serialize_entry("function", name)?,
                    ast::MembersSelector::Field(name) => m.serialize_entry("field", name)?,
                }
            }
        }
        if let Some(ModuleOrigin::Standard {
            bundle_digest,
            domain,
            source_digest,
        }) = self.origin
        {
            #[derive(Serialize)]
            struct Origin<'a> {
                kind: &'static str,
                bundle_digest: &'a str,
                domain: &'a str,
                source_digest: &'a str,
            }
            m.serialize_entry(
                "origin",
                &Origin {
                    kind: "standard",
                    bundle_digest,
                    domain,
                    source_digest,
                },
            )?;
        }
        m.end()
    }
}
fn insert(
    map: &mut BTreeMap<String, Value>,
    key: &str,
    prefix: &str,
    value: &impl Serialize,
    b: &mut Budget,
) -> Result<(), Diagnostic> {
    b.reserve(768 + 192 + key.len() + prefix.len())?;
    let value = b.value(value)?;
    map.insert(format!("{prefix}{key}"), value);
    Ok(())
}
fn references(value: &Value, shapes: &BTreeMap<String, Value>, pending: &mut BTreeSet<String>) {
    match value {
        Value::String(s) if shapes.contains_key(s) => {
            pending.insert(s.clone());
        }
        Value::Array(v) => {
            for v in v {
                references(v, shapes, pending);
            }
        }
        Value::Object(v) => {
            for (k, v) in v {
                if k != "origin" {
                    references(v, shapes, pending);
                }
            }
        }
        _ => {}
    }
}
pub(super) fn build(
    package: &Package,
    module: &ast::Module,
    program: &rava_core::VerifiedProgram,
    concepts: &BTreeMap<String, InterfaceConcept>,
    b: &mut Budget,
) -> Result<BTreeMap<ModuleIdentity, Value>, Diagnostic> {
    let start = b.used();
    let mut shapes = BTreeMap::<String, Value>::new();
    let origin = |name: &str| {
        package
            .modules
            .values()
            .find(|u| {
                name.strip_prefix(&u.domain)
                    .and_then(|s| s.strip_prefix('.'))
                    .is_some_and(|local| {
                        u.ast.records.iter().any(|d| d.name == local)
                            || u.ast.variants.iter().any(|d| d.name == local)
                            || u.ast.aliases.iter().any(|d| d.name == local)
                    })
            })
            .map(ModuleUnit::origin)
    };
    for r in &module.records {
        insert(
            &mut shapes,
            &r.name,
            "",
            &Row {
                shape: Shape::Record(r),
                identity: false,
                program,
                origin: origin(&r.name),
            },
            b,
        )?;
    }
    for v in &module.variants {
        insert(
            &mut shapes,
            &v.name,
            "",
            &Row {
                shape: Shape::Variant(v),
                identity: false,
                program,
                origin: origin(&v.name),
            },
            b,
        )?;
    }
    for a in &module.aliases {
        insert(
            &mut shapes,
            &a.name,
            "",
            &Row {
                shape: Shape::Alias(a),
                identity: false,
                program,
                origin: origin(&a.name),
            },
            b,
        )?;
    }
    let shapes_bytes = b.used() - start;
    let mut result = BTreeMap::new();
    for (owner, unit) in &package.modules {
        let before = b.used();
        let public = |category: &str, name: &str| {
            name.strip_prefix(&unit.domain)
                .and_then(|n| n.strip_prefix('.'))
                .is_some_and(|local| {
                    unit.ast.public.iter().any(|p| {
                        p.strip_prefix(category).and_then(|p| p.strip_prefix(':')) == Some(local)
                    })
                })
        };
        let mut declarations = BTreeMap::new();
        let mut add = |name: &str, category: &str, prefix: &str, shape| -> Result<(), Diagnostic> {
            if public(category, name) {
                insert(
                    &mut declarations,
                    name,
                    prefix,
                    &Row {
                        shape,
                        identity: true,
                        program,
                        origin: None,
                    },
                    b,
                )?;
            }
            Ok(())
        };
        for f in &module.functions {
            add(&f.name, "value", "value:", Shape::Function(f))?;
        }
        for r in &module.records {
            add(&r.name, "type", "type:", Shape::Record(r))?;
        }
        for v in &module.variants {
            add(&v.name, "type", "type:", Shape::Variant(v))?;
        }
        for a in &module.aliases {
            add(&a.name, "type", "type:", Shape::Alias(a))?;
        }
        for r in &module.rules {
            add(&r.name, "rule", "rule:", Shape::Rule(r))?;
        }
        for n in &module.nouns {
            if n.span.file() == unit.source.file()
                && unit
                    .ast
                    .public
                    .iter()
                    .any(|p| p.strip_prefix("noun:") == Some(&n.name))
            {
                insert(
                    &mut declarations,
                    &n.name,
                    "noun:",
                    &Row {
                        shape: Shape::Noun(n),
                        identity: true,
                        program,
                        origin: None,
                    },
                    b,
                )?;
            }
        }
        for n in &module.members {
            if n.span.file() == unit.source.file()
                && unit
                    .ast
                    .public
                    .iter()
                    .any(|p| p.strip_prefix("members:") == Some(&n.name))
            {
                insert(
                    &mut declarations,
                    &n.name,
                    "members:",
                    &Row {
                        shape: Shape::Members(n),
                        identity: true,
                        program,
                        origin: None,
                    },
                    b,
                )?;
            }
        }
        // Pending and visited keys are bounded by the complete checked shape inventory.
        b.reserve(
            1536 + shapes
                .keys()
                .map(|k| 2 * (192 + size_of::<String>() + k.len()))
                .sum::<usize>(),
        )?;
        let mut pending = BTreeSet::new();
        for d in declarations.values() {
            references(d, &shapes, &mut pending);
        }
        let mut layouts = BTreeMap::new();
        while let Some(name) = pending.pop_first() {
            if layouts.contains_key(&name) {
                continue;
            }
            let shape = &shapes[&name];
            references(shape, &shapes, &mut pending);
            if let Some(concept) = concepts.get(&name) {
                pending.extend(concept.dependencies.iter().cloned());
            }
            // Dependencies are verified shape keys by the checked concept producer.
            let value = b.value(shape)?;
            layouts.insert(name, value);
        }
        let mut reachable = b.vector(layouts.len())?;
        reachable.extend(layouts.keys().filter_map(|name| concepts.get(name)));
        reachable.sort_unstable_by(|a, b| a.sort_key.cmp(&b.sort_key));
        #[derive(Serialize)]
        struct Interface<'a> {
            version: u8,
            domain: &'a str,
            declarations: &'a BTreeMap<String, Value>,
            reachable_layouts: &'a BTreeMap<String, Value>,
            concepts: views::Concepts<'a>,
            #[serde(skip_serializing_if = "Option::is_none")]
            origin: Option<Value>,
        }
        // Origin is a fixed four-field record. Reserve its full bound before construction.
        let origin_bytes = match unit.origin() {
            ModuleOrigin::Standard {
                bundle_digest,
                domain,
                source_digest,
            } => 4096 + bundle_digest.len() + domain.len() + source_digest.len(),
            _ => 0,
        };
        b.reserve(origin_bytes)?;
        let view = Interface {
            version: 2,
            domain: &unit.domain,
            declarations: &declarations,
            reachable_layouts: &layouts,
            concepts: views::Concepts(&reachable),
            origin: standard_origin(unit.origin()),
        };
        let output_start = b.used();
        let value = b.value(&view)?;
        let owner = b.owner(owner)?;
        let charge = b.used() - output_start;
        result.insert(owner, value);
        drop(view);
        drop(reachable);
        drop(layouts);
        drop(declarations);
        drop(pending);
        b.release(b.used() - before - charge);
    }
    drop(shapes);
    b.release(shapes_bytes);
    Ok(result)
}
