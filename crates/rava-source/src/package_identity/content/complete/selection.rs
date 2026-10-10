//! Executable selection and all-row source inspection carry distinct authorities.
use super::*;

impl CompleteContentGraph {
    pub fn select<'a>(
        &'a self,
        configuration: &'a CheckedConfiguration,
        remaining_metadata: usize,
    ) -> Result<CheckedContentSelection<'a>, InputError> {
        let selected = configuration.record();
        require(
            selected.language_profile == self.context.language_profile
                && self
                    .context
                    .standard_bundle_digest
                    .as_ref()
                    .is_none_or(|digest| digest == &selected.expected_standard_bundle_digest),
            "Configuration differs from the complete content semantic context",
        )?;
        let mut budget =
            Budget::with_limit(size_of::<CheckedContentSelection<'_>>(), remaining_metadata)?;
        let mut rows = vector(&mut budget, self.packages.len())?;
        let mut sources = vector(&mut budget, self.modules.len())?;
        sources.resize(self.modules.len(), usize::MAX);
        for package in &self.packages {
            let root = package.instance == self.root;
            let row = if package.rows.is_empty() {
                require(
                    !root
                        || (selected.root_configuration.is_none()
                            && selected.root_features.is_empty()),
                    "fixed root content requires no selected row or features",
                )?;
                None
            } else if root {
                let name = selected.root_configuration.as_deref().ok_or(InputError(
                    "root build content requires an explicit configuration name",
                ))?;
                let index =
                    package
                        .rows
                        .iter()
                        .position(|row| row.name == name)
                        .ok_or(InputError(
                            "selected root configuration is absent from the complete content",
                        ))?;
                let row = &package.rows[index];
                require(
                    row.target == selected.target
                        && row.profile == selected.profile
                        && row.features == selected.root_features,
                    "selected root configuration differs in target, profile or features",
                )?;
                Some(index)
            } else {
                require(
                    package.feature_count == 0,
                    "dependency build content must be feature-free",
                )?;
                Some(
                    package
                        .rows
                        .iter()
                        .position(|row| {
                            row.target == selected.target && row.profile == selected.profile
                        })
                        .ok_or(InputError(
                            "dependency has no configuration for the selected target and profile",
                        ))?,
                )
            };
            rows.push(row);
            for choice in &package.choices {
                sources[choice.module] = chosen(choice, row);
            }
        }
        require(
            sources.iter().all(|index| *index != usize::MAX),
            "selection has an unbound module",
        )?;
        Ok(CheckedContentSelection {
            complete: self,
            configuration,
            sources,
            rows,
            metadata_bytes: budget.used(),
        })
    }
    pub fn row_names(&self, instance: &Digest) -> Option<impl Iterator<Item = Option<&str>>> {
        let package = self.package(instance)?;
        Some(
            (0..package.rows.len().max(1))
                .map(move |index| package.rows.get(index).map(|row| row.name.as_str())),
        )
    }
    pub fn source_row<'a>(
        &'a self,
        instance: &Digest,
        row: Option<&str>,
        remaining_metadata: usize,
    ) -> Result<ContentSourceRow<'a>, InputError> {
        let package = self
            .package(instance)
            .ok_or(InputError("source row names an unknown instance"))?;
        let row = if package.rows.is_empty() {
            require(row.is_none(), "fixed content has no named source row")?;
            None
        } else {
            Some(
                package
                    .rows
                    .iter()
                    .position(|value| Some(value.name.as_str()) == row)
                    .ok_or(InputError(
                        "source row name is absent from complete content",
                    ))?,
            )
        };
        let mut budget = Budget::with_limit(size_of::<ContentSourceRow<'_>>(), remaining_metadata)?;
        let mut sources = vector(&mut budget, package.choices.len())?;
        sources.extend(package.choices.iter().map(|choice| chosen(choice, row)));
        Ok(ContentSourceRow {
            complete: self,
            package,
            row,
            sources,
            metadata_bytes: budget.used(),
        })
    }
}
fn chosen(choice: &Choice, row: Option<usize>) -> usize {
    row.filter(|_| !choice.alternatives.is_empty())
        .map_or(choice.ordinary, |index| choice.alternatives[index])
}
impl<'a> CheckedContentSelection<'a> {
    pub fn semantic_context(&self) -> &'a SemanticContext {
        &self.complete.context
    }

    pub fn configuration(&self) -> &'a CheckedConfiguration {
        self.configuration
    }
    pub fn sources(&self) -> impl Iterator<Item = &'a ContentModule> + '_ {
        self.sources
            .iter()
            .map(|index| &self.complete.sources[*index])
    }
    pub fn source(&self, module: &ModuleId) -> Option<&'a ContentModule> {
        self.complete
            .modules
            .binary_search_by(|value| module_order(value, module))
            .ok()
            .map(|index| &self.complete.sources[self.sources[index]])
    }
    pub fn row_name(&self, instance: &Digest) -> Option<&'a str> {
        let index = self
            .complete
            .packages
            .binary_search_by(|value| value.instance.cmp(instance))
            .ok()?;
        self.rows[index].map(|row| self.complete.packages[index].rows[row].name.as_str())
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
}
impl<'a> ContentSourceRow<'a> {
    pub fn declared_sources(&self) -> &'a [ContentModule] {
        &self.complete.sources
    }
    pub fn semantic_context(&self) -> &'a SemanticContext {
        &self.complete.context
    }
    pub fn instance(&self) -> &'a Digest {
        &self.package.instance
    }
    pub fn name(&self) -> Option<&'a str> {
        self.row.map(|i| self.package.rows[i].name.as_str())
    }
    pub fn target(&self) -> Option<&'a str> {
        self.row.map(|i| self.package.rows[i].target.as_str())
    }
    pub fn profile(&self) -> Option<BuildProfile> {
        self.row.map(|i| self.package.rows[i].profile)
    }
    pub fn features(&self) -> &'a [String] {
        self.row
            .map_or(&[], |i| self.package.rows[i].features.as_slice())
    }
    pub fn sources(&self) -> impl Iterator<Item = &'a ContentModule> + '_ {
        self.sources
            .iter()
            .map(|index| &self.complete.sources[*index])
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
}
