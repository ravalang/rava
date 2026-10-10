use super::*;
use crate::{
    package::local::all_rows::standard::{ParsedStandard, StandardPlan, test_support::modules},
    standard::StandardContext,
};

fn transfer(
    plan: &StandardPlan<'_, '_>,
    baseline: usize,
    maximum: usize,
) -> Result<(Arc<SourceOwnershipTable>, usize, usize), Diagnostic> {
    let at = plan.sources()[0].source.span(0..0).unwrap();
    let mut budget = Budget::package(maximum, at, "captured Standard linking metadata bytes");
    budget.reserve(baseline)?;
    let before = budget.used();
    let mut sources = budget.vector(plan.sources().len())?;
    for original in plan.entries() {
        sources.push(crate::source_ownership::collect_with_budget(
            original.captured().snapshot().clone(),
            original.syntax().module(),
            original.owner(),
            None,
            &mut budget,
        )?);
    }
    let collection = budget.used() - before;
    let table = admit(sources, collection, &mut budget)?;
    Ok((table, budget.used() - baseline, budget.peak() - baseline))
}

#[test]
fn admitted_collection_transfers_once_with_exact_peak_and_one_byte_short() {
    let context = StandardContext::from_root("/absent-standard-transfer");
    let modules = modules(&["Rava.Codec", "Rava.Arguments"], &context);
    let parsed = ParsedStandard::new(&modules, &context, 4096).unwrap();
    let plan = StandardPlan::new(&parsed, 4096).unwrap();
    let baseline =
        4096 + modules.metadata_bytes() + parsed.metadata_bytes() + plan.metadata_bytes();
    let (table, metadata, peak) = transfer(&plan, baseline, MAXIMUM).unwrap();
    assert_eq!(metadata, table.metadata_bytes() + ARC_CONTROL);
    assert!(peak > metadata);
    for original in plan.sources() {
        assert!(std::ptr::eq(
            table.module(original.owner).unwrap().snapshot(),
            original.source,
        ));
    }
    drop(table);
    for _ in 0..2 {
        let (exact, actual_metadata, actual_peak) =
            transfer(&plan, baseline, baseline + peak).unwrap();
        assert_eq!(actual_metadata, metadata);
        assert_eq!(actual_peak, peak);
        drop(exact);
        let refusal = transfer(&plan, baseline, baseline + peak - 1)
            .err()
            .unwrap();
        assert_eq!(refusal.code, "E_LIMIT");
        let limit = refusal
            .explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .find_map(|fact| match &fact.value {
                rava_source::diagnostic::FactValue::Budget {
                    maximum: Some(maximum),
                    observed: Some(observed),
                    ..
                } => Some((*maximum as usize, *observed as usize)),
                _ => None,
            })
            .unwrap();
        assert_eq!(limit.0, baseline + peak - 1);
        assert_eq!(limit.1, baseline + peak);
    }
}
