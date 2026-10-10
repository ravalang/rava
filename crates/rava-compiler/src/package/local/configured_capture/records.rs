//! Borrowed canonical build-table projection with admitted ordering vectors.
use crate::package::{
    local::{
        identity::{Record, Writer, vector},
        inputs::LocalMetadataBudget,
    },
    manifest::build::{BuildAlternative, BuildConfiguration, BuildModule, BuildTable},
};
use rava_source::{Diagnostic, Span, canonical::Error};

pub(crate) struct Build<'a> {
    features: Vec<&'a str>,
    configurations: Vec<&'a BuildConfiguration>,
    modules: Vec<Module<'a>>,
}
struct Module<'a> {
    domain: &'a str,
    rows: &'a [BuildConfiguration],
    alternatives: Vec<&'a BuildAlternative>,
}
impl<'a> Build<'a> {
    pub(crate) fn prepare(
        value: &'a BuildTable,
        budget: &mut LocalMetadataBudget,
        at: Option<Span>,
    ) -> Result<Self, Diagnostic> {
        let mut features = vector(value.features().len(), budget, at)?;
        features.extend(value.features().iter().map(String::as_str));
        features.sort_unstable();
        let mut configurations = vector(value.configurations().len(), budget, at)?;
        configurations.extend(value.configurations());
        configurations.sort_unstable_by(|a, b| a.name().cmp(b.name()));
        let mut modules = vector(value.modules().len(), budget, at)?;
        for module in value.modules() {
            modules.push(Module::prepare(module, value.configurations(), budget, at)?);
        }
        modules.sort_unstable_by(|a, b| a.domain.cmp(b.domain));
        Ok(Self {
            features,
            configurations,
            modules,
        })
    }
}
impl<'a> Module<'a> {
    fn prepare(
        value: &'a BuildModule,
        rows: &'a [BuildConfiguration],
        budget: &mut LocalMetadataBudget,
        at: Option<Span>,
    ) -> Result<Self, Diagnostic> {
        let mut alternatives = vector(value.alternatives().len(), budget, at)?;
        alternatives.extend(value.alternatives());
        alternatives.sort_unstable_by(|a, b| {
            rows[a.configuration()]
                .name()
                .cmp(rows[b.configuration()].name())
        });
        Ok(Self {
            domain: value.domain(),
            rows,
            alternatives,
        })
    }
}
impl Record for Build<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[
            ("configurations", &self.configurations.as_slice()),
            ("features", &self.features.as_slice()),
            ("modules", &self.modules.as_slice()),
            ("schema", &1u64),
        ])
    }
}
impl Record for BuildConfiguration {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[
            ("features", &self.features()),
            ("name", &self.name()),
            ("profile", &self.profile().as_str()),
            ("target", &self.target()),
        ])
    }
}
impl Record for Module<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        struct Alternatives<'a>(&'a Module<'a>);
        impl Record for Alternatives<'_> {
            fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
                struct Alternative<'a>(&'a str, &'a str);
                impl Record for Alternative<'_> {
                    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
                        writer.object(&[("configuration", &self.0), ("path", &self.1)])
                    }
                }
                writer.array(
                    self.0.alternatives.iter().map(|row| {
                        Alternative(self.0.rows[row.configuration()].name(), row.path())
                    }),
                )
            }
        }
        writer.object(&[
            ("alternatives", &Alternatives(self)),
            ("domain", &self.domain),
        ])
    }
}
