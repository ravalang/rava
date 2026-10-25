//! Declaration registration and rewriting shared by package source contexts.
use super::{names::Resolver, *};

pub(super) fn append(
    r: &Resolver<'_>,
    module_identity: ModuleIdentity,
    mut m: ast::Module,
    linked: &mut ast::Module,
) -> Result<(), Diagnostic> {
    let domain = r.domain;
    let standard_calls = r.standard_calls;
    let empty = BTreeSet::new();
    r.declarations_work(&m)?;
    // Capture original declaration names before linking qualifies them.
    // Source origin comes from the admitted module, never its spelling.
    use rava_source::identity::{SymbolKey, SymbolKind};
    for (name, kind, category) in m
        .functions
        .iter()
        .map(|d| (&d.name, SymbolKind::Function, "value"))
        .chain(m.rules.iter().map(|d| (&d.name, SymbolKind::Rule, "rule")))
        .chain(m.nouns.iter().map(|d| (&d.name, SymbolKind::Noun, "noun")))
        .chain(
            m.members
                .iter()
                .map(|d| (&d.name, SymbolKind::Members, "members")),
        )
        .chain(m.constants.iter().filter_map(|d| match d {
            ast::Statement::Let { name, .. } => Some((name, SymbolKind::Constant, "value")),
            _ => None,
        }))
    {
        // Vocabulary declarations remain local to their source file.
        let resolved = if matches!(kind, SymbolKind::Noun | SymbolKind::Members) {
            if r.linked_symbols.is_some() {
                r.qualify_kind(name, kind)?
            } else {
                format!("{domain}.{name}")
            }
        } else {
            r.qualify(name, category)?
        };
        standard_calls.borrow_mut().symbols.insert(
            (kind, resolved),
            crate::standard_intrinsics::DeclarationOrigin {
                key: SymbolKey {
                    module: module_identity.clone(),
                    kind,
                    name: vec![name.clone()],
                },
                public: m.public.contains(&format!("{category}:{name}")),
            },
        );
    }
    for (name, kind) in m
        .records
        .iter()
        .map(|d| (&d.name, SymbolKind::Record))
        .chain(m.variants.iter().map(|d| (&d.name, SymbolKind::Variant)))
        .chain(m.aliases.iter().map(|d| (&d.name, SymbolKind::Alias)))
    {
        standard_calls.borrow_mut().declarations.insert(
            r.qualify(name, "type")?,
            crate::standard_intrinsics::DeclarationOrigin {
                key: SymbolKey {
                    module: module_identity.clone(),
                    kind,
                    name: vec![name.clone()],
                },
                public: m.public.contains(&format!("type:{name}")),
            },
        );
    }
    if let ModuleIdentity::Standard { domain, .. } = &module_identity {
        for carrier in rava_core::standard::CARRIERS
            .iter()
            .filter(|carrier| carrier.domain == domain)
        {
            standard_calls.borrow_mut().declarations.insert(
                crate::standard_intrinsics::kernel_binding(carrier).into(),
                crate::standard_intrinsics::DeclarationOrigin {
                    key: SymbolKey {
                        module: module_identity.clone(),
                        kind: SymbolKind::Builtin,
                        name: vec![carrier.kernel.into()],
                    },
                    public: false,
                },
            );
        }
    }
    for f in &mut m.functions {
        r.function(f, &empty, &empty, true)?;
    }
    for comparison in &mut m.comparisons {
        comparison.target = r.resolve(&comparison.target, "type", comparison.target_span)?;
        comparison.key = r.resolve(&comparison.key, "value", comparison.key_span)?;
    }
    for record in &mut m.records {
        for p in &record.generics {
            if r.alias_conflict(&p.name)? {
                return Err(r.generic_alias(&p.name, p.span));
            }
            r.lookup(record.generics.len(), p.name.len() + 1)?;
        }
        let generic = record.generics.iter().map(|p| p.name.clone()).collect();
        for f in &mut record.fields {
            r.ty(&mut f.ty, &generic)?;
        }
        record.name = r.qualify(&record.name, "type")?;
    }
    for v in &mut m.variants {
        for p in &v.generics {
            if r.alias_conflict(&p.name)? {
                return Err(r.generic_alias(&p.name, p.span));
            }
            r.lookup(v.generics.len(), p.name.len() + 1)?;
        }
        let generic = v.generics.iter().map(|p| p.name.clone()).collect();
        for c in &mut v.cases {
            if let Some(t) = &mut c.payload {
                r.ty(t, &generic)?;
            }
        }
        v.name = r.qualify(&v.name, "type")?;
    }
    for a in &mut m.aliases {
        r.ty(&mut a.target, &empty)?;
        a.name = r.qualify(&a.name, "type")?;
    }
    for n in &mut m.nouns {
        r.ty(&mut n.ty, &empty)?;
    }
    for member in &mut m.members {
        r.ty(&mut member.ty, &empty)?;
        if let ast::MembersSelector::Function(function) = &mut member.selector {
            *function = r.resolve(function, "value", member.selector_span)?;
        }
    }
    for rule in &mut m.rules {
        rule.name = r.qualify(&rule.name, "rule")?;
        match &mut rule.body {
            ast::RuleBody::Predicate {
                subject,
                expression,
            } => {
                r.ty(subject, &empty)?;
                r.expr(expression, &empty, &empty)?;
            }
            ast::RuleBody::Sentence {
                mode: ast::QuantifierMode::Count(_, count),
                ..
            } => r.expr(count, &empty, &empty)?,
            ast::RuleBody::Sentence { .. } => {}
        }
    }
    for c in &mut m.constants {
        if let ast::Statement::Let {
            name,
            annotation,
            value,
            ..
        } = c
        {
            if let Some(t) = annotation {
                r.ty(t, &empty)?;
            }
            r.expr(value, &empty, &empty)?;
            *name = r.qualify(name, "value")?;
        }
    }
    for written in &m.public {
        if let Some((category, name)) = written.split_once(':') {
            let name = match category {
                "noun" => r.qualify_kind(name, SymbolKind::Noun)?,
                "members" => r.qualify_kind(name, SymbolKind::Members)?,
                _ => r.qualify(name, category)?,
            };
            r.lookup(
                linked.public.len() + m.public.len(),
                category.len() + name.len() + 2,
            )?;
            linked.public.insert(format!("{category}:{name}"));
        }
    }
    linked.records.extend(m.records);
    linked.variants.extend(m.variants);
    linked.functions.extend(m.functions);
    linked.aliases.extend(m.aliases);
    linked.rules.extend(m.rules);
    linked.nouns.extend(m.nouns);
    linked.members.extend(m.members);
    linked.constants.extend(m.constants);
    linked.comparisons.extend(m.comparisons);
    linked.tokens.extend(m.tokens);
    Ok(())
}
