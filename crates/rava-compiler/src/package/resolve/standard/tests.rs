use super::*;
use crate::package::local::all_rows::standard::{ParsedStandard, test_support::*};
use crate::standard::StandardContext;

#[test]
fn captured_standard_linking_matches_ordinary_names_calls_and_originals() {
    let context = StandardContext::from_root("/absent-linker-standard");
    let modules = modules(
        &["Rava.Codec", "Rava.Arguments", "Rava.String", "Rava.Json"],
        &context,
    );
    let parsed = ParsedStandard::new(&modules, &context, 0).unwrap();
    let plan = StandardPlan::new(&parsed, 0).unwrap();
    let baseline = modules.metadata_bytes() + parsed.metadata_bytes() + plan.metadata_bytes();
    let (module, calls) = link(&plan, baseline).unwrap();
    assert!(calls.linked_symbols.is_none() && calls.presentation.is_none());
    for source in plan.sources() {
        let owner = calls
            .source_ownership()
            .unwrap()
            .unwrap()
            .module(source.owner)
            .unwrap();
        assert!(std::ptr::eq(owner.snapshot(), source.source));
        for function in &source.declarations.functions {
            let name = format!("{}.{}", source.owner.domain().unwrap(), function.name);
            assert!(module.functions.iter().any(|f| f.name == name));
            assert_eq!(
                calls.symbols[&(SymbolKind::Function, name)].key.module,
                *source.owner
            );
        }
    }
    assert!(calls.entries.iter().all(|(span, operation)| {
        operation.bundle_digest == rava_stdlib::BUNDLE_DIGEST
            && plan.sources().iter().any(|source| {
                source
                    .source
                    .slice(*span)
                    .is_ok_and(|text| text.starts_with("_rava_"))
            })
    }));
    let ordinary = ordinary(&["Rava.Codec", "Rava.Arguments", "Rava.String", "Rava.Json"]);
    let (expected, expected_calls) = ordinary.linked_with_standard(true, None).unwrap();
    let mut expected_names: Vec<_> = expected
        .functions
        .iter()
        .filter(|f| f.name.starts_with("Rava."))
        .map(|f| f.name.as_str())
        .collect();
    let mut names = module
        .functions
        .iter()
        .map(|f| f.name.as_str())
        .collect::<Vec<_>>();
    names.sort_unstable();
    expected_names.sort_unstable();
    assert_eq!(names, expected_names);
    assert_eq!(
        format!("{:?}", calls.declarations),
        format!(
            "{:?}",
            expected_calls
                .declarations
                .iter()
                .filter(|(_, origin)| matches!(origin.key.module, ModuleIdentity::Standard { .. }))
                .collect::<BTreeMap<_, _>>()
        )
    );
    let intrinsics = |calls: &Calls| {
        let mut rows = calls
            .entries
            .iter()
            .map(|(_, op)| {
                (
                    op.operation as u32,
                    op.domain.clone(),
                    op.bundle_digest.clone(),
                    op.source_digest.clone(),
                )
            })
            .collect::<Vec<_>>();
        rows.sort_unstable();
        rows
    };
    assert_eq!(intrinsics(&calls), intrinsics(&expected_calls));
}

#[test]
fn linked_workspace_refuses_exhausted_external_allowance_before_result() {
    let context = StandardContext::from_root("/absent-linker-budget");
    let modules = modules(&["Rava.String"], &context);
    let parsed = ParsedStandard::new(&modules, &context, 0).unwrap();
    let plan = StandardPlan::new(&parsed, 0).unwrap();
    assert_eq!(link(&plan, MAXIMUM).err().unwrap().code, "E_LIMIT");
}
