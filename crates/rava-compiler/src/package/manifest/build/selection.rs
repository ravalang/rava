//! Selection borrows an admitted Configuration and opens no source or tool.
use super::*;

impl BuildManifest {
    pub(crate) fn select(
        &self,
        configuration: &CheckedConfiguration,
        role: LocalRole,
    ) -> Result<BuildSelection<'_>, Diagnostic> {
        let selected = configuration.record();
        let row = match (&self.build, role) {
            (None, LocalRole::Application) => {
                if selected.root_configuration.is_some() || !selected.root_features.is_empty() {
                    return Err(invalid(
                        self.source(),
                        &[],
                        "a configuration without a root row or features for this manifest",
                        "a selected build row or root features",
                    ));
                }
                None
            }
            (None, LocalRole::Dependency) => None,
            (Some(build), LocalRole::Application) => {
                let row = selected.root_configuration.as_ref().and_then(|name| {
                    build
                        .configurations
                        .iter()
                        .position(|row| &row.name == name)
                });
                let Some(index) = row else {
                    let mut error = Invalid::value(
                        &["build".into(), "configurations".into()],
                        "an explicitly selected configuration declared here",
                        selected
                            .root_configuration
                            .as_deref()
                            .unwrap_or("no selected row"),
                    );
                    error.alternatives = build
                        .configurations
                        .iter()
                        .map(|row| row.name.clone())
                        .collect();
                    return Err((*error).diagnostic(self.source()));
                };
                let row = &build.configurations[index];
                for (field, equal, expected, observed) in [
                    (
                        "target",
                        row.target == selected.target,
                        row.target.as_str(),
                        selected.target.as_str(),
                    ),
                    (
                        "profile",
                        row.profile == selected.profile,
                        row.profile.as_str(),
                        selected.profile.as_str(),
                    ),
                ] {
                    if !equal {
                        return Err(invalid(
                            self.source(),
                            &row_path(index, field),
                            &format!(
                                "selected {field} `{expected}` for configuration `{}`",
                                row.name
                            ),
                            observed,
                        ));
                    }
                }
                if row.features != selected.root_features {
                    return Err(invalid(
                        self.source(),
                        &row_path(index, "features"),
                        &format!(
                            "the exact selected features [{}] for configuration `{}`",
                            row.features.join(", "),
                            row.name
                        ),
                        format!("[{}]", selected.root_features.join(", ")),
                    ));
                }
                Some(index)
            }
            (Some(build), LocalRole::Dependency) => {
                if !build.features.is_empty() {
                    return Err(invalid(
                        self.source(),
                        &["build".into(), "features".into()],
                        "an empty declared feature list for a dependency",
                        build.features.join(", "),
                    ));
                }
                // Schema admission makes every row a subset of that empty list
                // and makes target/profile tuples unique.
                let row = build.configurations.iter().position(|row| {
                    row.target == selected.target && row.profile == selected.profile
                });
                let Some(index) = row else {
                    return Err(invalid(
                        self.source(),
                        &["build".into(), "configurations".into()],
                        &format!(
                            "a dependency row for {} with profile {}",
                            selected.target,
                            selected.profile.as_str()
                        ),
                        "no matching row",
                    ));
                };
                Some(index)
            }
        };
        Ok(BuildSelection {
            _manifest: self,
            _row: row,
        })
    }
}
impl<'a> BuildSelection<'a> {
    #[cfg(test)]
    pub(crate) fn configuration(&self) -> Option<&'a BuildConfiguration> {
        self._row
            .map(|i| &self._manifest.build.as_ref().unwrap().configurations[i])
    }
    #[cfg(test)]
    pub(crate) fn modules(&self) -> impl Iterator<Item = (&'a str, &'a str)> + '_ {
        self._manifest
            .manifest
            .modules
            .iter()
            .map(|(domain, ordinary)| {
                let path = self
                    ._row
                    .and_then(|row| {
                        self._manifest
                            .build
                            .as_ref()
                            .unwrap()
                            .modules
                            .iter()
                            .find(|module| &module.domain == domain)
                            .map(|module| {
                                module
                                    .alternatives
                                    .iter()
                                    .find(|alternative| alternative.configuration == row)
                                    .expect("complete alternatives")
                                    .path
                                    .as_str()
                            })
                    })
                    .unwrap_or(ordinary.as_str());
                (domain.as_str(), path)
            })
    }
}
