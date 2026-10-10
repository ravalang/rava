use super::*;
use crate::{
    elaboration::checked_rows::{
        RowAuthorities, check_complete_row,
        test_support::{plain_configuration, snapshot},
    },
    package::local::{
        CapturedStandard, configured_capture::ConfiguredLocalCapture, snapshots::SnapshotNodeInput,
    },
    standard::StandardContext,
    standard_intrinsics::{Calls, DeclarationOrigin},
};
use rava_core::source_ownership::SourceOwnershipTable;
use std::sync::Arc;

pub(super) const PROJECT: &str = "[project]\nname='prepared'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
pub(super) const ROOT: &str = "domain App\npublic def answer() ret Int =\n  return 42\n";
pub(super) const CHILD: &str = "domain Child\npublic type Box with any T has\n  private item of T\ntype Secret has\n  ids of List of Int\npublic type Answer is either\n  Yes\n  or No with Int\nrule positive for Int =\n  it > 0\nalias Positive to Validated of Int by positive\nalias Unused to String\ndef helper() ret Int =\n  return 1\npublic def accept(value of Int) ret Outcome of (Validated of Int by positive) because RuleViolation of (Int) =\n  return value must satisfy positive\npublic def keep(from secret of Secret) ret Secret =\n  return secret\npublic noun secret names Secret\ndef entries(from secret of Secret) ret List of Int =\n  return secret.ids\npublic members values of Secret use entries\n";
pub(super) fn node(
    name: &str,
    manifest: &str,
    files: &[(&str, &str)],
    edges: &[(&str, u32)],
) -> SnapshotNodeInput {
    SnapshotNodeInput {
        manifest: snapshot(&format!("/prepared/{name}/rava.toml"), manifest),
        files: files
            .iter()
            .map(|(path, text)| {
                (
                    (*path).into(),
                    snapshot(&format!("/prepared/{name}/{path}"), text),
                )
            })
            .collect(),
        local_edges: edges
            .iter()
            .map(|(name, index)| ((*name).into(), *index))
            .collect(),
    }
}
pub(super) fn materialize(nodes: Vec<SnapshotNodeInput>) -> ConfiguredModuleSet {
    ConfiguredLocalCapture::from_snapshots(nodes, plain_configuration(), 2048)
        .unwrap()
        .materialize_selected(
            &StandardContext::from_root("/absent-prepared-standard"),
            CapturedStandard::Inputs(&[]),
            512,
        )
        .unwrap()
}
pub(super) fn library(domain: &str) -> String {
    format!(
        "{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['{domain}']\n[modules]\n{domain}='main.rava'\n"
    )
}
pub(super) fn graph(left: &str, right: Option<&str>, empty: bool) -> ConfiguredModuleSet {
    let root = format!(
        "{PROJECT}[modules]\nApp='main.rava'\n[dependencies.Child]\npath='../child/rava.toml'\n"
    );
    let mut child = library("Child");
    let mut files = vec![("main.rava", left)];
    if empty {
        child.push_str("Empty='empty.rava'\n");
        files.push(("empty.rava", "domain Empty\n"));
    }
    if let Some(right) = right {
        let other = if rava_stdlib::TARGET == "aarch64-apple-darwin" {
            "aarch64-unknown-linux-gnu"
        } else {
            "aarch64-apple-darwin"
        };
        child.push_str(&format!("[build]\nschema=1\nfeatures=[]\n[[build.configurations]]\nname='left'\ntarget='{}'\nprofile='development'\nfeatures=[]\n[[build.configurations]]\nname='right'\ntarget='{other}'\nprofile='development'\nfeatures=[]\n[build.modules.Child]\nalternatives=[{{configuration='left',path='main.rava'}},{{configuration='right',path='other.rava'}}]\n", rava_stdlib::TARGET));
        files.push(("other.rava", right));
    }
    materialize(vec![
        node("app", &root, &[("main.rava", ROOT)], &[("Child", 1)]),
        node("child", &child, &files, &[]),
    ])
}
pub(super) fn checked<'a>(
    plan: &'a RowPlan<'_, '_>,
) -> crate::elaboration::checked_rows::CheckedRowSummary<'a> {
    let mut module = rava_syntax::Module::default();
    let mut calls = Calls::default();
    let mut owners = Vec::new();
    for original in plan.sources() {
        let source = original.declarations;
        assert!(source.imports.is_empty());
        // These are the originating instance's own originals. Its empty sibling
        // modules contribute ownership without adding declarations to the checker.
        module.public.extend(source.public.iter().cloned());
        module.constants.extend(source.constants.iter().cloned());
        module.rules.extend(source.rules.iter().cloned());
        module.nouns.extend(source.nouns.iter().cloned());
        module.members.extend(source.members.iter().cloned());
        module.aliases.extend(source.aliases.iter().cloned());
        module.variants.extend(source.variants.iter().cloned());
        module.records.extend(source.records.iter().cloned());
        module
            .comparisons
            .extend(source.comparisons.iter().cloned());
        module.functions.extend(source.functions.iter().cloned());
        module.tokens.extend(source.tokens.iter().cloned());
        let owner = crate::source_ownership::collect(
            Arc::new(original.source.clone()),
            source,
            original.owner.clone(),
        );
        for declaration in &owner.declarations {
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
                public: source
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
        owners.push(owner);
    }
    calls.source_ownership = Some(Ok(Arc::new(
        SourceOwnershipTable::new_row_with_metadata_limit(
            owners,
            vec![],
            plan.originals().row(),
            &[],
            MAXIMUM,
        )
        .unwrap()
        .into_table(),
    )));
    check_complete_row(
        module,
        calls,
        RowAuthorities {
            originals: plan.sources(),
            graph: None,
            example_imports: None,
        },
        1024 * 1024,
    )
    .unwrap_or_else(|errors| panic!("{errors:#?}"))
}
pub(super) fn complete<'a, 'c: 'a>(
    modules: &'c ConfiguredModuleSet,
    schedule: &RowSchedule<'c>,
    plans: &'a RowPlans<'_, 'c>,
) -> (CheckedRowStore<'a>, Vec<(&'c Digest, StoredDependencyId)>) {
    let at = plans.plans()[0].sources()[0].source.span(0..0).unwrap();
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let mut completed = Vec::new();
    for instance in schedule
        .instances()
        .filter(|i| *i != modules.instances().root())
    {
        let mut rows = Vec::new();
        for plan in plans
            .plans()
            .iter()
            .filter(|p| p.originals().row().instance() == instance)
        {
            rows.push(
                store
                    .append(checked(plan), plan.originals(), 16384)
                    .unwrap(),
            );
        }
        let dependency = store
            .complete_dependency(schedule, instance, &rows, 16384)
            .unwrap();
        completed.push((instance, dependency));
    }
    completed.sort_by(|a, b| a.0.cmp(b.0));
    (store, completed)
}
pub(super) fn bindings<'a, 'c: 'a>(
    completed: &'a [(&'c Digest, StoredDependencyId)],
) -> Vec<(&'a Digest, &'a StoredDependencyId)> {
    completed
        .iter()
        .map(|(digest, handle)| (*digest, handle))
        .collect()
}
pub(super) fn direct<'a, 'c: 'a>(
    modules: &ConfiguredModuleSet,
    completed: &'a [(&'c Digest, StoredDependencyId)],
) -> Vec<(&'a Digest, &'a StoredDependencyId)> {
    let root = modules
        .instances()
        .instance(modules.instances().root().as_str())
        .unwrap();
    bindings(completed)
        .into_iter()
        .filter(|(digest, _)| root.dependencies().iter().any(|e| &e.instance == *digest))
        .collect()
}
pub(super) fn extra(
    schedule: &RowSchedule<'_>,
    parsed: &ParsedOriginals<'_>,
    plans: &RowPlans<'_, '_>,
) -> usize {
    schedule.metadata_bytes() + parsed.metadata_bytes() + plans.metadata_bytes() + 16384
}
pub(super) fn validate(error: &Diagnostic, modules: &ConfiguredModuleSet) {
    error.explanation.as_ref().unwrap().validate().unwrap();
    for label in &error.labels {
        let discovered = modules.discovery().nodes().iter().any(|node| {
            std::iter::once(node.manifest_source())
                .chain(node.files().iter().map(|file| file.source()))
                .any(|source| source.slice(label.span).is_ok())
        });
        let captured = modules
            .sources()
            .iter()
            .any(|source| source.snapshot().slice(label.span).is_ok());
        assert!(
            discovered || captured,
            "diagnostic label must belong to an exact discovered or captured original: {label:?}"
        );
    }
}
