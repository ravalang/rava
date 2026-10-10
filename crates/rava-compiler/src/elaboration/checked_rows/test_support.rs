use super::*;
#[allow(dead_code)]
use crate::configuration_fixture;
use crate::{
    package::local::{
        CapturedStandard, all_rows::schedule::RowOriginals,
        configured_capture::ConfiguredLocalCapture, configured_modules::ConfiguredModuleSet,
        snapshots::SnapshotNodeInput,
    },
    standard::StandardContext,
    standard_intrinsics::DeclarationOrigin,
};
use rava_core::source_ownership::{AdmittedSourceModule, SourceOwnershipTable};
use rava_source::{
    SourceLimit, SourceSnapshot, SourceStore,
    configuration::{
        BuildProfile, CheckedConfiguration, ConfigurationSelection, MAX_CONFIGURATION_BYTES,
    },
    identity::{ModuleIdentity, SymbolKind},
};
pub(super) const SIMPLE: &str = "domain App\npublic def answer() ret Int =\n  return 42\n";
pub(super) fn snapshot(name: &str, text: &str) -> SourceSnapshot {
    SourceStore::default()
        .add(name, text.as_bytes(), SourceLimit::default())
        .unwrap()
        .as_ref()
        .clone()
}
pub(super) fn configuration(right: bool) -> Arc<CheckedConfiguration> {
    Arc::new(
        configuration_fixture::catalog(crate::package::hash)
            .select(
                ConfigurationSelection {
                    root_configuration: Some(if right { "right" } else { "left" }),
                    root_features: if right { &["alternate"] } else { &[] },
                    target: rava_stdlib::TARGET,
                    profile: BuildProfile::Development,
                },
                MAX_CONFIGURATION_BYTES,
            )
            .unwrap(),
    )
}
pub(in crate::elaboration) fn modules(left: &str, right: &str) -> ConfiguredModuleSet {
    modules_named("indexed", left, right)
}
pub(super) fn modules_named(name: &str, left: &str, right: &str) -> ConfiguredModuleSet {
    let manifest = format!(
        "[project]\nname='{name}'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='left.rava'\n[build]\nschema=1\nfeatures=['alternate']\n[[build.configurations]]\nname='left'\ntarget='{}'\nprofile='development'\nfeatures=[]\n[[build.configurations]]\nname='right'\ntarget='{}'\nprofile='development'\nfeatures=['alternate']\n[build.modules.App]\nalternatives=[{{configuration='left',path='left.rava'}},{{configuration='right',path='right.rava'}}]\n",
        rava_stdlib::TARGET,
        rava_stdlib::TARGET
    );
    ConfiguredLocalCapture::from_snapshots(
        vec![SnapshotNodeInput {
            manifest: snapshot("/index/rava.toml", &manifest),
            files: vec![
                ("left.rava".into(), snapshot("/index/left.rava", left)),
                ("right.rava".into(), snapshot("/index/right.rava", right)),
            ],
            local_edges: vec![],
        }],
        configuration(false),
        2048,
    )
    .unwrap()
    .materialize_selected(
        &StandardContext::from_root("/absent-index-standard"),
        CapturedStandard::Inputs(&[]),
        512,
    )
    .unwrap()
}
pub(in crate::elaboration) struct PreparedRow<'a> {
    pub(super) owner: ModuleIdentity,
    pub(super) source: &'a SourceSnapshot,
    pub(super) module: ast::Module,
    pub(super) calls: Calls,
}
impl<'a> PreparedRow<'a> {
    pub(in crate::elaboration) fn new(
        modules: &ConfiguredModuleSet,
        originals: &'a RowOriginals<'_>,
        right: bool,
    ) -> Self {
        Self::new_for_configuration(modules, originals, &configuration(right))
    }
    pub(super) fn new_for_configuration(
        modules: &ConfiguredModuleSet,
        originals: &'a RowOriginals<'_>,
        configuration: &CheckedConfiguration,
    ) -> Self {
        let original = &originals.sources()[0];
        let owner = ModuleIdentity::Local {
            instance: originals.row().instance().as_str().into(),
            domain: "App".into(),
        };
        let source = original.captured().source();
        let module = ast::parse(source).unwrap();
        let source_owner =
            crate::source_ownership::collect(Arc::new(source.clone()), &module, owner.clone());
        let mut calls = Calls::default();
        for declaration in &source_owner.declarations {
            let key = &declaration.key;
            if key.name.len() != 1 {
                continue;
            }
            let category = match key.kind {
                SymbolKind::Function | SymbolKind::Constant => "value",
                SymbolKind::Rule => "rule",
                SymbolKind::Noun => "noun",
                SymbolKind::Members => "members",
                _ => "type",
            };
            let origin = DeclarationOrigin {
                key: key.clone(),
                public: module
                    .public
                    .contains(&format!("{category}:{}", key.name[0])),
            };
            if matches!(
                key.kind,
                SymbolKind::Record | SymbolKind::Variant | SymbolKind::Alias
            ) {
                calls.declarations.insert(key.name[0].clone(), origin);
            } else {
                calls
                    .symbols
                    .insert((key.kind, key.name[0].clone()), origin);
            }
        }
        let selection = modules.content().select(configuration, MAXIMUM).unwrap();
        let assertion = AdmittedSourceModule {
            module: owner.clone(),
            relative_path: original.content().path().into(),
            length: source.text().len(),
            source_digest: original.content().digest().clone(),
        };
        calls.source_ownership = Some(Ok(Arc::new(
            SourceOwnershipTable::new_selected_with_metadata_limit(
                vec![source_owner],
                vec![],
                &selection,
                &[assertion],
                MAXIMUM,
            )
            .unwrap(),
        )));
        Self {
            owner,
            source,
            module,
            calls,
        }
    }
    pub(in crate::elaboration) fn original(&self) -> CommonSource<'_> {
        CommonSource {
            owner: &self.owner,
            source: self.source,
            declarations: &self.module,
        }
    }
    pub(in crate::elaboration) fn check<'b>(
        &self,
        originals: &'b [CommonSource<'b>],
    ) -> CheckedRowSummary<'b> {
        check_complete_row(
            self.module.clone(),
            self.calls.clone(),
            RowAuthorities {
                originals,
                graph: None,
                example_imports: None,
            },
            1024 * 1024,
        )
        .unwrap_or_else(|e| panic!("{e:#?}"))
    }
}
pub(super) fn validate(error: &Diagnostic, source: &SourceSnapshot) {
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(
        error
            .labels
            .iter()
            .all(|label| source.slice(label.span).is_ok())
    );
}

pub(super) fn plain_configuration() -> Arc<CheckedConfiguration> {
    Arc::new(configuration_fixture::configuration(crate::package::hash))
}
