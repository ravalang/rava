//! Optional receiving work is borrowed from the same prepared import cursor.
use super::*;

#[cfg(test)]
mod tests;

impl Resolver<'_> {
    pub(super) fn contains_symbol(
        &self,
        symbols: &Symbols,
        category: &str,
        name: &str,
    ) -> Result<bool, Diagnostic> {
        if symbols.checked.is_some() {
            return Ok(symbols
                .checked_name(category, name, &mut |n| self.admit(n))?
                .is_some());
        }
        let names = match category {
            "type" => &symbols.types,
            "rule" => &symbols.rules,
            _ => &symbols.values,
        };
        self.contains(names, name)
    }
    pub(super) fn symbol_kind(
        &self,
        symbols: &Symbols,
        category: &str,
        name: &str,
    ) -> Result<Option<SymbolKind>, Diagnostic> {
        if symbols.checked.is_some() {
            return Ok(symbols
                .checked_name(category, name, &mut |n| self.admit(n))?
                .map(|n| n.kind));
        }
        self.lookup(symbols.kinds.len(), category.len() + name.len() + 2)?;
        Ok(symbols.kinds.get(&(category.into(), name.into())).copied())
    }
    pub(super) fn symbol_origin(
        &self,
        symbols: &Symbols,
        category: &str,
        name: &str,
    ) -> Result<Option<Span>, Diagnostic> {
        if symbols.checked.is_some() {
            return Ok(symbols
                .checked_name(category, name, &mut |n| self.admit(n))?
                .map(|n| n.span));
        }
        self.lookup(symbols.origins.len(), category.len() + name.len() + 2)?;
        Ok(symbols
            .origins
            .get(&(category.into(), name.into()))
            .copied())
    }
    pub(super) fn symbol_public(
        &self,
        symbols: &Symbols,
        category: &str,
        name: &str,
    ) -> Result<bool, Diagnostic> {
        if symbols.checked.is_some() {
            return Ok(symbols
                .checked_name(category, name, &mut |n| self.admit(n))?
                .is_some_and(|n| n.public));
        }
        self.lookup(symbols.public.len(), category.len() + name.len() + 2)?;
        Ok(symbols.public.contains(&format!("{category}:{name}")))
    }
    pub(super) fn symbol_alternatives(
        &self,
        symbols: &Symbols,
        category: &str,
        public: bool,
        alias: Option<&str>,
    ) -> Result<Vec<String>, Diagnostic> {
        let mut names = Vec::new();
        let mut add = |name: &str| -> Result<(), Diagnostic> {
            self.admit(name.len() + alias.map_or(0, |a| a.len() + 1) + 4)?;
            if names.len() == names.capacity() {
                self.admit(names.len().saturating_mul(3) + 1)?;
            }
            names.push(alias.map_or_else(|| name.into(), |alias| format!("{alias}.{name}")));
            Ok(())
        };
        if let Some(checked) = &symbols.checked {
            for name in checked {
                self.admit(2 * category.len() + 3)?;
                if name.category == category && (!public || name.public) {
                    add(&name.text)?;
                }
            }
        } else if public {
            self.admit(category.len() + 1)?;
            let prefix = format!("{category}:");
            for name in &symbols.public {
                self.admit(2 * prefix.len() + 1)?;
                if let Some(name) = name.strip_prefix(&prefix) {
                    add(name)?;
                }
            }
        } else {
            let candidates = match category {
                "type" => &symbols.types,
                "rule" => &symbols.rules,
                _ => &symbols.values,
            };
            for name in candidates {
                add(name)?;
            }
        }
        Ok(names)
    }
    pub(super) fn unknown(
        &self,
        name: &str,
        category: &str,
        owner: &str,
        alternatives: Vec<String>,
        at: Span,
    ) -> Result<Diagnostic, Diagnostic> {
        if self.namespace_work.is_none() {
            return Ok(d::unknown(name, category, owner, alternatives, at));
        }
        let mut candidate_bytes = 0usize;
        for candidate in alternatives.iter().take(256) {
            self.admit(3)?;
            candidate_bytes = candidate_bytes.saturating_add(candidate.len());
        }
        // Name fact + primary message; eight namespace/seven owner copies;
        // alternative, hint, edit and preview descendants. Twice the summed
        // formatted lengths covers pinned String spare capacity and overlap.
        let text_bytes = name
            .len()
            .saturating_mul(4)
            .saturating_add(category.len().saturating_mul(16))
            .saturating_add(owner.len().saturating_mul(16))
            .saturating_add(candidate_bytes.saturating_mul(16))
            .saturating_add(4096);
        let reserve = self
            .namespace_diagnostics
            .expect("metered resolver diagnostic budget");
        self.admit(12)?;
        reserve(d::unknown_work_metadata_bytes().saturating_add(text_bytes))?;
        d::unknown_with_work(name, category, owner, alternatives, at, &mut |count| {
            self.admit(count)
        })
    }

    pub(in crate::package::resolve) fn admit(&self, count: usize) -> Result<(), Diagnostic> {
        self.namespace_work.map_or(Ok(()), |charge| charge(count))
    }
    pub(in crate::package::resolve) fn lookup(
        &self,
        count: usize,
        query: usize,
    ) -> Result<(), Diagnostic> {
        let comparisons = crate::package::interface::admission::btree_comparisons(count);
        self.admit(
            comparisons
                .saturating_mul(2usize.saturating_mul(query.saturating_add(2)))
                .saturating_add(1),
        )
    }
    pub(in crate::package::resolve) fn namespace(
        &self,
        owner: &ModuleIdentity,
    ) -> Result<&Symbols, Diagnostic> {
        let found = if let Some(index) = self.namespace_index {
            index.get(owner, &mut |count| self.admit(count))?
        } else {
            self.lookup(
                self.symbols.len(),
                super::super::storage::identity_bytes(owner) + 1,
            )?;
            self.symbols.get(owner)
        };
        found.ok_or_else(|| {
            crate::elaboration::interface_concepts::reference_failure(
                "receiving source namespace",
                "Each resolver target needs its admitted original module namespace.",
                self.source.span(0..0).expect("resolver original span"),
            )
        })
    }
    pub(super) fn own_namespace(&self) -> Result<&Symbols, Diagnostic> {
        self.admit(1)?;
        match self.own_namespace {
            Some(own) => Ok(own),
            None => self.namespace(self.owner),
        }
    }
    pub(super) fn receiving_name(
        &self,
        linked: &local::LinkedSymbols,
        owner: &ModuleIdentity,
        kind: SymbolKind,
        name: &str,
    ) -> Result<String, Diagnostic> {
        let spelling = if self.namespace_work.is_some() {
            linked.spelling_for_with_work(owner, kind, name, &mut |count| self.admit(count))?
        } else {
            linked.spelling_for(owner, kind, name)
        }
        .expect("checked declaration has a linker spelling");
        self.admit(spelling.len() + 1)?;
        Ok(spelling.into())
    }
    pub(in crate::package::resolve) fn contains(
        &self,
        scope: &BTreeSet<String>,
        name: &str,
    ) -> Result<bool, Diagnostic> {
        self.lookup(scope.len(), name.len())?;
        Ok(scope.contains(name))
    }
    pub(in crate::package::resolve) fn alias_conflict(
        &self,
        name: &str,
    ) -> Result<bool, Diagnostic> {
        self.lookup(self.aliases.len(), name.len())?;
        self.lookup(self.alias_origins.len(), name.len())?;
        Ok(self.aliases.contains_key(name))
    }
    pub(in crate::package::resolve) fn copy_names(
        &self,
        scope: &BTreeSet<String>,
    ) -> Result<(), Diagnostic> {
        if self.namespace_work.is_some() {
            for name in scope {
                self.admit(1)?;
                // Copies and the ordered generic-union merge can inspect this
                // same borrowed word while its old/new scope owners coexist.
                self.admit(name.len().saturating_mul(3))?;
            }
        }
        Ok(())
    }
    pub(in crate::package::resolve) fn clone_scope(
        &self,
        scope: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>, Diagnostic> {
        self.copy_names(scope)?;
        Ok(scope.clone())
    }
    pub(in crate::package::resolve) fn insert_local(
        &self,
        scope: &mut BTreeSet<String>,
        name: &str,
    ) -> Result<(), Diagnostic> {
        self.lookup(scope.len() + 1, name.len())?;
        self.admit(name.len() + 1)?;
        scope.insert(name.into());
        Ok(())
    }
    pub(in crate::package::resolve) fn primitive(&self, name: &str) -> Result<bool, Diagnostic> {
        self.admit(
            crate::catalog::PRIMITIVES
                .len()
                .saturating_mul(name.len() + 1),
        )?;
        Ok(crate::catalog::primitive(name).is_some())
    }
    pub(in crate::package::resolve) fn declarations_work(
        &self,
        module: &ast::Module,
    ) -> Result<(), Diagnostic> {
        if self.namespace_work.is_none() {
            return Ok(());
        }
        let count = module.records.len()
            + module.variants.len()
            + module.aliases.len()
            + module.functions.len()
            + module.rules.len()
            + module.constants.len()
            + module.nouns.len()
            + module.members.len();
        let prior = {
            let calls = self.standard_calls.borrow();
            calls.declarations.len() + calls.symbols.len()
        };
        let names = module
            .records
            .iter()
            .map(|d| &d.name)
            .chain(module.variants.iter().map(|d| &d.name))
            .chain(module.aliases.iter().map(|d| &d.name))
            .chain(module.functions.iter().map(|d| &d.name))
            .chain(module.rules.iter().map(|d| &d.name))
            .chain(module.nouns.iter().map(|d| &d.name))
            .chain(module.members.iter().map(|d| &d.name))
            .chain(module.constants.iter().filter_map(|s| match s {
                ast::Statement::Let { name, .. } => Some(name),
                _ => None,
            }));
        for name in names {
            self.lookup(module.public.len(), name.len() + 9)?;
            self.lookup(prior + count, 27)?;
            self.admit(super::super::storage::identity_bytes(self.owner) + name.len() + 9)?;
        }
        Ok(())
    }
}
