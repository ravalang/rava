//! Owned checked imports compose without retaining imported source declarations.
use super::super::{calls_storage, imports::ReceivingRigid, storage::RetainedSize, typed_storage};
use super::*;
use rava_source::identity::SymbolKey;

#[derive(Clone, Default)]
pub(in crate::elaboration) struct ImportedHeaderState {
    pub(in crate::elaboration) nominals: Vec<ImportedNominal>,
    pub(in crate::elaboration) aliases: Vec<ImportedAlias>,
    pub(in crate::elaboration) rules: Vec<ImportedRule>,
    pub(in crate::elaboration) constants: Vec<ImportedConstant>,
    pub(in crate::elaboration) nouns: Vec<ImportedNoun>,
    pub(in crate::elaboration) members: Vec<ImportedMembers>,
}

#[derive(Clone)]
pub(in crate::elaboration) struct ImportedOriginal {
    pub(in crate::elaboration) name: String,
    pub(in crate::elaboration) key: SymbolKey,
    // Original visibility remains part of the retained admitted declaration.
    pub(in crate::elaboration) _public: bool,
    pub(in crate::elaboration) declaration_span: Span,
    pub(in crate::elaboration) name_span: Span,
}

#[derive(Clone)]
pub(in crate::elaboration) struct ImportedNominal {
    pub(in crate::elaboration) name: String,
    pub(in crate::elaboration) public: bool,
    pub(in crate::elaboration) name_span: Span,
    pub(in crate::elaboration::checked_rows) generics: Vec<ReceivingRigid>,
    // This is the single nominal value queried for layout, access and comparison.
    // It also owns the canonical declaration key and original declaration span.
    pub(in crate::elaboration) concept: concepts::CheckedConcept,
}

#[cfg(test)]
impl ImportedNominal {
    pub(in crate::elaboration) fn from_checked_monomorphic_for_test(
        concept: concepts::CheckedConcept,
        name: String,
        public: bool,
        name_span: Span,
    ) -> Self {
        assert!(concept.parameters.is_empty());
        Self {
            name,
            public,
            name_span,
            generics: Vec::new(),
            concept,
        }
    }
}

#[derive(Clone)]
pub(in crate::elaboration) struct ImportedAlias {
    pub(in crate::elaboration) original: ImportedOriginal,
    pub(in crate::elaboration) parameters: Vec<usize>,
    pub(in crate::elaboration) target: Ty,
}

#[derive(Clone)]
pub(in crate::elaboration) struct ImportedRule {
    pub(in crate::elaboration) original: ImportedOriginal,
    pub(in crate::elaboration) subject: Ty,
    pub(in crate::elaboration) fingerprint: String,
    pub(in crate::elaboration) dependencies: Vec<String>,
    pub(in crate::elaboration) selector: Option<String>,
    pub(in crate::elaboration) policy: Option<String>,
    pub(in crate::elaboration) threshold: Option<String>,
    pub(in crate::elaboration) function: Option<usize>,
}

#[derive(Clone)]
pub(in crate::elaboration) struct ImportedConstant {
    pub(in crate::elaboration) original: ImportedOriginal,
    pub(in crate::elaboration) ty: Ty,
    pub(in crate::elaboration) initializer: usize,
}

#[derive(Clone)]
pub(in crate::elaboration) struct ImportedNoun {
    pub(in crate::elaboration) original: ImportedOriginal,
    pub(in crate::elaboration) checked: CheckedNoun,
}

#[derive(Clone)]
pub(in crate::elaboration) struct ImportedMembers {
    pub(in crate::elaboration) original: ImportedOriginal,
    pub(in crate::elaboration) selector: Option<SymbolKey>,
    pub(in crate::elaboration) checked: CheckedMembersHeader,
}

impl ImportedHeaderState {
    // The installer orders each completed vector by its receiving spelling.
    pub(in crate::elaboration) fn nominal(&self, name: &str) -> Option<&ImportedNominal> {
        self.nominals
            .binary_search_by(|row| row.name.as_str().cmp(name))
            .ok()
            .map(|index| &self.nominals[index])
    }
    pub(in crate::elaboration) fn alias(&self, name: &str) -> Option<&ImportedAlias> {
        self.aliases
            .binary_search_by(|row| row.original.name.as_str().cmp(name))
            .ok()
            .map(|index| &self.aliases[index])
    }
    pub(in crate::elaboration) fn rule(&self, name: &str) -> Option<&ImportedRule> {
        self.rules
            .binary_search_by(|row| row.original.name.as_str().cmp(name))
            .ok()
            .map(|index| &self.rules[index])
    }
    pub(in crate::elaboration) fn constant(&self, name: &str) -> Option<&ImportedConstant> {
        self.constants
            .binary_search_by(|row| row.original.name.as_str().cmp(name))
            .ok()
            .map(|index| &self.constants[index])
    }

    /// The containing Checker header admits all inline records and Vec headers.
    pub(in crate::elaboration::checked_rows) fn add_storage(
        &self,
        size: &mut RetainedSize<'_>,
    ) -> Result<(), Diagnostic> {
        let Self {
            nominals,
            aliases,
            rules,
            constants,
            nouns,
            members,
        } = self;
        size.vector(nominals)?;
        for ImportedNominal {
            name,
            public: _,
            name_span: _,
            generics,
            concept,
        } in nominals
        {
            size.text(name)?;
            size.vector(generics)?;
            for ReceivingRigid {
                id: _,
                name,
                span: _,
            } in generics
            {
                size.shared(name, |_, _| Ok(()))?;
            }
            typed_storage::add_concept(concept, size)?;
        }
        size.vector(aliases)?;
        for ImportedAlias {
            original,
            parameters,
            target,
        } in aliases
        {
            add_original(original, size)?;
            size.vector(parameters)?;
            typed_storage::add_type(target, size)?;
        }
        size.vector(rules)?;
        for ImportedRule {
            original,
            subject,
            fingerprint,
            dependencies,
            selector,
            policy,
            threshold,
            function: _,
        } in rules
        {
            add_original(original, size)?;
            typed_storage::add_type(subject, size)?;
            size.text(fingerprint)?;
            size.vector(dependencies)?;
            for name in dependencies {
                size.text(name)?;
            }
            for value in [selector, policy, threshold].into_iter().flatten() {
                size.text(value)?;
            }
        }
        size.vector(constants)?;
        for ImportedConstant {
            original,
            ty,
            initializer: _,
        } in constants
        {
            add_original(original, size)?;
            typed_storage::add_type(ty, size)?;
        }
        size.vector(nouns)?;
        for ImportedNoun { original, checked } in nouns {
            add_original(original, size)?;
            let CheckedNoun {
                subject,
                name_span: _,
                declaration_span: _,
            } = checked;
            typed_storage::add_type(subject, size)?;
        }
        size.vector(members)?;
        for ImportedMembers {
            original,
            selector,
            checked,
        } in members
        {
            add_original(original, size)?;
            if let Some(selector) = selector {
                calls_storage::add_key(selector, size)?;
            }
            let CheckedMembersHeader {
                subject,
                selector,
                name_span: _,
                declaration_span: _,
            } = checked;
            typed_storage::add_type(subject, size)?;
            selector.add_storage(size)?;
        }
        Ok(())
    }
}

fn add_original(value: &ImportedOriginal, size: &mut RetainedSize<'_>) -> Result<(), Diagnostic> {
    let ImportedOriginal {
        name,
        key,
        _public: _,
        declaration_span: _,
        name_span: _,
    } = value;
    size.text(name)?;
    calls_storage::add_key(key, size)
}

#[cfg(test)]
mod tests;
