use super::{test_support::*, *};
use crate::package::local::all_rows::test_support::snapshot;
use rava_source::{SourceLimit, SourceStore};
use std::sync::Arc;

const ALL: &[&str] = &[
    "Rava.Arguments",
    "Rava.Codec",
    "Rava.Failure",
    "Rava.Json",
    "Rava.Mathematics",
    "Rava.String",
];
#[test]
fn shipped_union_is_parsed_once_in_exact_originals_and_dependency_order() {
    let context = StandardContext::from_root("/absent-captured-standard-owner");
    let modules = modules(ALL, &context);
    PARSE_COUNT.with(|count| count.set(0));
    let parsed = ParsedStandard::new(&modules, &context, 1024).unwrap();
    assert_eq!(parsed.entries().len(), ALL.len());
    PARSE_COUNT.with(|count| assert_eq!(count.get(), ALL.len()));
    let plan = StandardPlan::new(&parsed, 2048).unwrap();
    assert!(std::ptr::eq(plan.modules(), &modules));
    assert!(std::ptr::eq(plan.context(), &context));
    plan.validate(
        modules.discovery().nodes()[0]
            .manifest_source()
            .span(0..0)
            .unwrap(),
    )
    .unwrap();
    for (ordinal, source) in plan.sources().iter().enumerate() {
        let original = &parsed.entries()[ordinal];
        assert!(std::ptr::eq(source.owner, original.captured().module()));
        assert!(std::ptr::eq(
            source.source,
            original.captured().snapshot().as_ref()
        ));
        assert!(std::ptr::eq(
            source.declarations,
            original.syntax().module()
        ));
        let here = plan
            .order()
            .iter()
            .position(|index| *index == ordinal)
            .unwrap();
        for import in &source.declarations.imports {
            let target = plan
                .sources()
                .iter()
                .position(|s| s.owner.domain() == Some(import.domain.as_str()))
                .unwrap();
            assert!(
                plan.order()
                    .iter()
                    .position(|index| *index == target)
                    .unwrap()
                    < here
            );
        }
    }
    PARSE_COUNT.with(|count| assert_eq!(count.get(), ALL.len()));
}
#[test]
fn empty_union_borrows_the_explicit_capture_and_context_without_parsing() {
    let context = StandardContext::from_root("/absent-empty-standard-owner");
    let modules = modules(&[], &context);
    PARSE_COUNT.with(|count| count.set(0));
    let parsed = ParsedStandard::new(&modules, &context, 0).unwrap();
    let plan = StandardPlan::new(&parsed, 0).unwrap();
    assert!(plan.is_empty());
    assert!(plan.order().is_empty());
    PARSE_COUNT.with(|count| assert_eq!(count.get(), 0));
}
#[test]
fn transport_rejects_missing_extra_or_changed_payload_before_parse() {
    let context = StandardContext::from_root("/absent-invalid-standard-owner");
    let mut missing = inputs(&["Rava.Codec"]);
    missing.pop();
    assert!(capture(nodes(&["Rava.Codec"], LOCAL), missing, &context).is_err());
    assert!(capture(nodes(&[], LOCAL), inputs(&["Rava.String"]), &context).is_err());
    let mut changed = inputs(&["Rava.String"]);
    changed[0].source = Arc::new(snapshot(
        "/changed-standard.rava",
        &(changed[0].source.text().to_owned() + "\n"),
    ));
    assert!(capture(nodes(&["Rava.String"], LOCAL), changed, &context).is_err());
}
#[test]
fn original_validator_rejects_foreign_role_owner_path_and_recaptured_bytes() {
    let context = StandardContext::from_root("/absent-original-validator");
    let modules = modules(&["Rava.String"], &context);
    let captured = modules
        .sources()
        .iter()
        .find(|s| s.role() == SourceRole::Standard)
        .unwrap();
    let at = captured.snapshot().span(0..0).unwrap();
    let copy = || PhysicalModuleSource {
        module: captured.module.clone(),
        role: captured.role,
        node: captured.node,
        relative_path: captured.relative_path.clone(),
        snapshot: captured.snapshot.clone(),
        representative: captured.representative,
    };
    for mutation in 0..5 {
        let mut source = copy();
        match mutation {
            0 => source.role = SourceRole::Application,
            1 => {
                source.module = ModuleIdentity::Standard {
                    bundle_digest: "0".repeat(64),
                    domain: "Rava.String".into(),
                }
            }
            2 => {
                source.module = ModuleIdentity::Local {
                    instance: "0".repeat(64),
                    domain: "Rava.String".into(),
                }
            }
            3 => source.relative_path.push_str(".foreign"),
            _ => {
                source.snapshot = Arc::new(snapshot(
                    captured.snapshot().name(),
                    captured.snapshot().text(),
                ))
            }
        }
        assert!(validate_original(&source, at).is_err());
    }
    let mut source_store = SourceStore::default();
    let first = source_store
        .add(
            "revision.rava",
            captured.snapshot().text().as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let revised = source_store
        .revise(
            first.file(),
            captured.snapshot().text().as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let mut source = copy();
    source.snapshot = revised;
    assert!(validate_original(&source, at).is_err());
}
#[test]
fn plan_rejects_equal_text_recapture_or_changed_original_name_and_order() {
    let context = StandardContext::from_root("/absent-plan-membership");
    let modules = modules(&["Rava.Codec"], &context);
    let parsed = ParsedStandard::new(&modules, &context, 0).unwrap();
    let mut plan = StandardPlan::new(&parsed, 0).unwrap();
    let at = plan.sources[0].source.span(0..0).unwrap();
    let original = plan.sources[0].source;
    let recaptured = snapshot(original.name(), original.text());
    plan.sources[0].source = &recaptured;
    assert!(plan.validate(at).is_err());
    let renamed = snapshot("/renamed-standard.rava", original.text());
    plan.sources[0].source = &renamed;
    assert!(plan.validate(at).is_err());
    plan.sources[0].source = original;
    plan.order[0] = plan.sources.len();
    assert!(plan.validate(at).is_err());
}
#[test]
fn parsed_and_plan_receipts_keep_nonzero_and_one_byte_short_peaks() {
    let context = StandardContext::from_root("/absent-standard-receipts");
    let modules = modules(&["Rava.Codec"], &context);
    let parsed = ParsedStandard::new(&modules, &context, 4096).unwrap();
    let exact = MAXIMUM - modules.metadata_bytes() - parsed.peak_metadata_bytes();
    let repeated = ParsedStandard::new(&modules, &context, exact).unwrap();
    assert_eq!(parsed.metadata_bytes(), repeated.metadata_bytes());
    assert_eq!(
        ParsedStandard::new(&modules, &context, exact + 1)
            .err()
            .unwrap()[0]
            .code,
        "E_LIMIT"
    );
    let plan = StandardPlan::new(&parsed, 8192).unwrap();
    let exact =
        MAXIMUM - modules.metadata_bytes() - parsed.metadata_bytes() - plan.peak_metadata_bytes();
    assert_eq!(
        StandardPlan::new(&parsed, exact).unwrap().metadata_bytes(),
        plan.metadata_bytes()
    );
    assert_eq!(
        StandardPlan::new(&parsed, exact + 1).err().unwrap().code,
        "E_LIMIT"
    );
}
