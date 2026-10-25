//! Canonical internal interface records, independent of original source coordinates.
use super::*;
use serde_json::{Value, json};
pub(crate) mod admission;
pub(crate) mod common;
mod defaults;
mod legacy;
mod legacy_lock;
mod resolved;
mod views;
fn ty(t: &ast::Type) -> Value {
    match t {
        ast::Type::Named(n) => json!({"name":n.name}),
        ast::Type::Applied(a) => {
            json!({"name":a.name,"arguments":a.arguments.iter().map(ty).collect::<Vec<_>>()})
        }
        ast::Type::Function(f) => {
            json!({"function":f.parameters.iter().map(|(label,t)|json!({"label":label,"type":ty(t)})).collect::<Vec<_>>(),"result":ty(&f.result),"effects":sorted(&f.effects)})
        }
        _ => json!(format!("{t:?}")),
    }
}
fn sorted(v: &[String]) -> Vec<&String> {
    let mut v = v.iter().collect::<Vec<_>>();
    v.sort();
    v
}
fn standard_origin(origin: &ModuleOrigin) -> Option<Value> {
    match origin {
        ModuleOrigin::Standard {
            bundle_digest,
            domain,
            source_digest,
        } => Some(
            json!({"kind":"standard","bundle_digest":bundle_digest,"domain":domain,"source_digest":source_digest}),
        ),
        ModuleOrigin::Project { .. } | ModuleOrigin::Resolved => None,
    }
}
fn interface_failure(errors: Vec<Diagnostic>, source: &rava_source::SourceSnapshot) -> Diagnostic {
    errors.into_iter().next().unwrap_or_else(|| {
        crate::elaboration::interface_concepts::reference_failure(
            source.name(),
            "The checked concept interface must retain a diagnostic when projection fails.",
            source.span(0..0).expect("empty source range"),
        )
    })
}
impl Package {
    /// `additional_bytes` is the remaining allowance for new interface metadata.
    /// The caller has already reserved retained graph, program and cache storage.
    /// Semantic parsing/checking retains its established independent limits.
    pub fn interfaces_with_metadata_limit(
        &self,
        program: &rava_core::VerifiedProgram,
        additional_bytes: usize,
    ) -> Result<BTreeMap<ModuleIdentity, Value>, Diagnostic> {
        let available =
            additional_bytes.min(admission::MAXIMUM.saturating_sub(self.metadata_bytes()));
        let extra_retained = admission::MAXIMUM - self.metadata_bytes() - available;
        let mut budget = admission::Budget::new(
            available,
            self.manifest_source.span(0..0).expect("empty source span"),
        );
        let (module, calls) =
            self.linked_with_standard_with_metadata_limit(true, None, extra_retained)?;
        budget.reserve(
            calls
                .linked_symbols
                .as_ref()
                .map_or(0, |s| s.metadata_bytes()),
        )?;
        if let Some(ownership) = calls.source_ownership()? {
            budget.reserve(
                ownership
                    .metadata_bytes()
                    .saturating_add(2 * std::mem::size_of::<usize>()),
            )?;
        }
        budget.reserve(
            calls
                .presentation
                .as_ref()
                .map_or(0, |p| p.metadata_bytes()),
        )?;
        if let Some(presentation) = &calls.presentation {
            budget.attach_presentation(presentation);
        }
        let checked = crate::elaboration::interface_concepts::checked_with_budget(
            module.clone(),
            &calls,
            &mut budget,
        )
        .map_err(|errors| interface_failure(errors, &self.manifest_source))?;
        if self.resolved_sources.is_none() {
            return legacy::build(self, &module, program, &checked.concepts, &mut budget);
        }
        resolved::build(
            self,
            &module,
            &calls,
            &checked.concepts,
            &checked.rules,
            &mut budget,
        )
    }
    pub fn interfaces(
        &self,
        program: &rava_core::VerifiedProgram,
    ) -> Result<BTreeMap<ModuleIdentity, Value>, Diagnostic> {
        if let Some(graph) = self.resolved_sources.as_ref() {
            let retained = graph
                .metadata_bytes()
                .saturating_add(program.concepts().map_or(0, |c| {
                    c.ownership()
                        .metadata_bytes()
                        .saturating_add(2 * std::mem::size_of::<usize>())
                }));
            return self.interfaces_with_metadata_limit(
                program,
                admission::MAXIMUM.saturating_sub(retained),
            );
        }
        let (m, calls) = self.linked_with_standard(true, None)?;
        let concepts = crate::elaboration::interface_concepts::checked(m.clone(), &calls)
            .map_err(|errors| interface_failure(errors, &self.manifest_source))?;
        let mut shapes = BTreeMap::<String, Value>::new();
        for r in &m.records {
            shapes.insert(r.name.clone(),json!({"kind":"record","generics":r.generics.iter().map(|g|&g.name).collect::<Vec<_>>(),"fields":r.fields.iter().map(|f|json!({"name":f.name,"type":ty(&f.ty)})).collect::<Vec<_>>()}));
        }
        for v in &m.variants {
            shapes.insert(v.name.clone(),json!({"kind":"variant","generics":v.generics.iter().map(|g|&g.name).collect::<Vec<_>>(),"cases":v.cases.iter().map(|c|json!({"name":c.name,"payload":c.payload.as_ref().map(ty)})).collect::<Vec<_>>()}));
        }
        for a in &m.aliases {
            shapes.insert(
                a.name.clone(),
                json!({"kind":"alias","target":ty(&a.target)}),
            );
        }
        for (_, unit) in &self.modules {
            let domain = &unit.domain;
            if let Some(origin) = standard_origin(unit.origin()) {
                for name in unit
                    .ast
                    .records
                    .iter()
                    .map(|item| &item.name)
                    .chain(unit.ast.variants.iter().map(|item| &item.name))
                    .chain(unit.ast.aliases.iter().map(|item| &item.name))
                {
                    if let Some(shape) = shapes.get_mut(&format!("{domain}.{name}")) {
                        shape["origin"] = origin.clone();
                    }
                }
            }
        }
        fn references(
            value: &Value,
            shapes: &BTreeMap<String, Value>,
            pending: &mut BTreeSet<String>,
        ) {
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
                    for (key, value) in v {
                        if key != "origin" {
                            references(value, shapes, pending);
                        }
                    }
                }
                _ => {}
            }
        }
        let mut result = BTreeMap::new();
        for (owner, unit) in &self.modules {
            let domain = &unit.domain;
            let mut declarations = BTreeMap::<String, Value>::new();
            let public = |category: &str, name: &str| {
                name.strip_prefix(&format!("{domain}."))
                    .is_some_and(|local| unit.ast.public.contains(&format!("{category}:{local}")))
            };
            for f in &m.functions {
                if public("value", &f.name) {
                    let mut constraints = f
                        .constraints
                        .iter()
                        .map(|c| {
                            format!("{}:{}", c.name, if c.order { "order" } else { "equality" })
                        })
                        .collect::<Vec<_>>();
                    constraints.sort();
                    declarations.insert(format!("value:{}",f.name), json!({"kind":"function","identity":f.name,"generics":f.generics.iter().map(|g|&g.name).collect::<Vec<_>>(),"parameters":f.parameters.iter().map(|p| { let mut value = json!({"label":p.label,"type":ty(&p.ty)}); if let Some(default) = &p.default { value["default"] = serde_json::to_value(defaults::Literal { value: default, calls: None }).expect("checked constant default"); } value }).collect::<Vec<_>>(),"result":ty(&f.result),"effects":sorted(&f.effects),"constraints":constraints}));
                }
            }
            for r in &m.records {
                if public("type", &r.name) {
                    declarations.insert(format!("type:{}",r.name),json!({"kind":"record","identity":r.name,"generics":r.generics.iter().map(|g|&g.name).collect::<Vec<_>>(),"fields":r.fields.iter().map(|f|json!({"name":f.name,"type":ty(&f.ty)})).collect::<Vec<_>>()}));
                }
            }
            for v in &m.variants {
                if public("type", &v.name) {
                    declarations.insert(format!("type:{}",v.name),json!({"kind":"variant","identity":v.name,"generics":v.generics.iter().map(|g|&g.name).collect::<Vec<_>>(),"cases":v.cases.iter().map(|c|json!({"name":c.name,"payload":c.payload.as_ref().map(ty)})).collect::<Vec<_>>()}));
                }
            }
            for a in &m.aliases {
                if public("type", &a.name) {
                    declarations.insert(
                        format!("type:{}", a.name),
                        json!({"kind":"alias","identity":a.name,"target":ty(&a.target)}),
                    );
                }
            }
            for r in &m.rules {
                if public("rule", &r.name) {
                    declarations.insert(format!("rule:{}",r.name),json!({"kind":"rule","identity":r.name,"effects":[],"subject":program.explanations().iter().find(|e| e.name == r.name && e.fingerprint.is_some()).map(|e|&e.input_type),"fingerprint":program.explanations().iter().find(|e| e.name == r.name && e.fingerprint.is_some()).and_then(|e|e.fingerprint.as_ref())}));
                }
            }
            for n in &m.nouns {
                if n.span.file() == unit.source.file()
                    && unit.ast.public.contains(&format!("noun:{}", n.name))
                {
                    declarations.insert(
                        format!("noun:{}", n.name),
                        json!({"kind":"noun","name":n.name,"type":ty(&n.ty)}),
                    );
                }
            }
            for n in &m.members {
                if n.span.file() == unit.source.file()
                    && unit.ast.public.contains(&format!("members:{}", n.name))
                {
                    let mut value = json!({"kind":"members","name":n.name,"type":ty(&n.ty)});
                    match &n.selector {
                        ast::MembersSelector::Function(name) => value["function"] = json!(name),
                        ast::MembersSelector::Field(name) => value["field"] = json!(name),
                    }
                    declarations.insert(format!("members:{}", n.name), value);
                }
            }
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
                layouts.insert(name, shape.clone());
            }
            let mut reachable_concepts = layouts
                .keys()
                .filter_map(|name| concepts.get(name))
                .collect::<Vec<_>>();
            reachable_concepts.sort_by(|left, right| left.sort_key.cmp(&right.sort_key));
            let concept_values = reachable_concepts
                .iter()
                .map(|concept| &concept.value)
                .collect::<Vec<_>>();
            let mut interface = json!({"version":2,"domain":domain,"declarations":declarations,"reachable_layouts":layouts,"concepts":concept_values});
            if let Some(origin) = standard_origin(unit.origin()) {
                interface["origin"] = origin;
            }
            result.insert(owner.clone(), interface);
        }
        Ok(result)
    }
    pub fn lock_data(&self, program: &rava_core::VerifiedProgram) -> Result<Value, Diagnostic> {
        self.manifest.require_project_graph(&self.manifest_source)?;
        let interfaces = self.interfaces(program)?;
        let mut modules = BTreeMap::new();
        let mut dependencies = BTreeMap::<String, String>::new();
        for owner in &self.order {
            let unit = &self.modules[owner];
            let domain = &unit.domain;
            let source = hash(unit.source.text().as_bytes());
            let interface = hash(interfaces[owner].to_string().as_bytes());
            let imports: BTreeMap<_, _> = unit
                .ast
                .imports
                .iter()
                .map(|i| (i.alias.clone(), i.domain.clone()))
                .collect();
            let inputs: BTreeMap<_, _> = unit
                .ast
                .imports
                .iter()
                .map(|i| (i.domain.clone(), dependencies[&i.domain].clone()))
                .collect();
            let mut identity =
                json!({"source":source,"interface":interface,"imports":imports,"inputs":inputs});
            if let ModuleOrigin::Standard { bundle_digest, .. } = &unit.origin {
                identity["standard_bundle"] = json!(bundle_digest);
            }
            let dependency = hash(identity.to_string().as_bytes());
            dependencies.insert(domain.clone(), dependency.clone());
            modules.insert(domain, json!({"path":unit.path,"source_hash":source,"interface_hash":interface,"dependency_hash":dependency,"imports":imports}));
        }
        let mut lock = json!({"lock_version":1,"language":self.manifest.language().language(),"compiler_profile":"M06-04-tasks","manifest_hash":hash(self.manifest.data.to_string().as_bytes()),"profiles":{"unicode":"16.0.0","markdown":"commonmark-0.31.2-safe","json":"rfc8259-rava-exact-1","html":"rava-safe-0.1-m06-02","jsx":"rava-safe-0.1-m06-02","entities":"web_atoms-0.2.6","markdown_parser":"pulldown-cmark-0.13.4","markdown_serializer":"pulldown-cmark-to-cmark-22.0.0","url":"url-2.5.8","time_data":"jiff-tzdb-0.1.8/2026c"},"adapters":self.manifest.data.get("adapters").map(|a|serde_json::to_value(a).expect("TOML value serializes")),"modules":modules,"graph_hash":hash(serde_json::to_vec(&dependencies).expect("map serializes").as_slice())});
        lock["profiles"]["concepts"] = json!("rava.concepts/1");
        if let Some(mut standard) = self.standard_identity() {
            lock["lock_version"] = json!(2);
            standard["selected"] = json!(self.manifest.standard);
            for (_, unit) in &self.modules {
                let domain = &unit.domain;
                if !unit.is_project() {
                    lock["modules"][domain]["origin"] = json!("standard");
                }
            }
            lock["standard"] = standard;
        }
        if !self.manifest.adapter_identities.is_empty() {
            lock["adapter_identities"] = serde_json::to_value(&self.manifest.adapter_identities)
                .expect("identities serialize");
        }
        Ok(lock)
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    #[test]
    fn empty_projection_error_retains_manifest_source_and_required_evidence() {
        use rava_source::{
            SourceLimit, SourceStore,
            diagnostic::{FactValue, Reason},
        };
        let source = SourceStore::default()
            .add(
                "rava.toml",
                b"[project]\nname='example'\n",
                SourceLimit::default(),
            )
            .unwrap();
        let error = interface_failure(vec![], &source);
        assert_eq!(error.labels[0].span, source.span(0..0).unwrap());
        let explanation = error.explanation.as_ref().unwrap();
        assert_eq!(explanation.reason, Reason::MetadataReference);
        explanation.validate().unwrap();
        assert!(explanation.facts.iter().any(|fact| matches!(&fact.value,
            FactValue::Source { name, byte_offset: Some(0), byte_length: Some(0) } if name == "rava.toml")));
        let original = interface_failure(vec![error.clone()], &source);
        assert_eq!(original.message, error.message);
        assert_eq!(original.labels[0].span, error.labels[0].span);
    }
}
