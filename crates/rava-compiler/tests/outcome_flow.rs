//! Regression checking for outcome obligations through pipelines and guarded matches.
use rava_source::{SourceLimit, SourceStore};
fn check(name: &str) -> Result<rava_core::VerifiedProgram, Vec<rava_source::Diagnostic>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/outcome-flow")
        .join(format!("{name}.rava"));
    let bytes = std::fs::read(&path).unwrap();
    let source = SourceStore::default()
        .add(
            path.to_string_lossy().into_owned(),
            &bytes,
            SourceLimit::default(),
        )
        .unwrap();
    rava_compiler::compile(&source)
}

#[test]
fn pipeline_initial_perfect() {
    let result = check("pipeline_initial_perfect");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn pipeline_initial_outer_imperfect() {
    let result = check("pipeline_initial_outer_imperfect");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn pipeline_initial_inner_imperfect() {
    let result = check("pipeline_initial_inner_imperfect");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn pipeline_stage_perfect() {
    let result = check("pipeline_stage_perfect");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn pipeline_stage_imperfect() {
    let result = check("pipeline_stage_imperfect");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn pipeline_ignored_real_outcome() {
    let errors = check("pipeline_ignored_real_outcome").unwrap_err();
    assert_eq!(errors[0].code, "E_UNDETERMINED_TYPE", "{errors:?}");
}

#[test]
fn pipeline_real_outcome_must_be_consumed() {
    let errors = check("pipeline_real_outcome_must_be_consumed").unwrap_err();
    assert_eq!(errors[0].code, "E_UNCONSUMED_RESULT", "{errors:?}");
}

#[test]
fn guard_wildcard_true() {
    let result = check("guard_wildcard_true");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_pair_true() {
    let result = check("guard_pair_true");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_record_true() {
    let result = check("guard_record_true");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_unit_true() {
    let result = check("guard_unit_true");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_single_case_true() {
    let result = check("guard_single_case_true");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_wildcard_false() {
    let result = check("guard_wildcard_false");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_pair_false() {
    let result = check("guard_pair_false");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_record_false() {
    let result = check("guard_record_false");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_unit_false() {
    let result = check("guard_unit_false");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_single_case_false() {
    let result = check("guard_single_case_false");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_all_bool_true() {
    let result = check("guard_all_bool_true");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_all_bool_false() {
    let result = check("guard_all_bool_false");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_all_variant_true() {
    let result = check("guard_all_variant_true");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_all_variant_false() {
    let result = check("guard_all_variant_false");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_all_list_true() {
    let result = check("guard_all_list_true");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_all_list_false() {
    let result = check("guard_all_list_false");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_equivalent_integer() {
    let result = check("guard_equivalent_integer");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_equivalent_negative() {
    let result = check("guard_equivalent_negative");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_equivalent_number() {
    let result = check("guard_equivalent_number");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_equivalent_string() {
    let result = check("guard_equivalent_string");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_refutable_bypass_boolean() {
    let errors = check("guard_refutable_bypass_boolean").unwrap_err();
    assert_eq!(errors[0].code, "E_UNCONSUMED_RESULT", "{errors:?}");
}

#[test]
fn guard_refutable_bypass_integer() {
    let errors = check("guard_refutable_bypass_integer").unwrap_err();
    assert_eq!(errors[0].code, "E_UNCONSUMED_RESULT", "{errors:?}");
}

#[test]
fn guard_refutable_bypass_list() {
    let errors = check("guard_refutable_bypass_list").unwrap_err();
    assert_eq!(errors[0].code, "E_UNCONSUMED_RESULT", "{errors:?}");
}

#[test]
fn guard_short_circuit_keeps_unconsumed_path() {
    let errors = check("guard_short_circuit_keeps_unconsumed_path").unwrap_err();
    assert_eq!(errors[0].code, "E_UNCONSUMED_RESULT", "{errors:?}");
}

#[test]
fn guard_later_owned_binding_is_checked() {
    let errors = check("guard_later_owned_binding_is_checked").unwrap_err();
    assert_eq!(errors[0].code, "E_UNCONSUMED_RESULT", "{errors:?}");
}

#[test]
fn boolean_guard_and_body_consumption_covers_every_completion_path() {
    // Five independent choices: consumption in each guard, each selected
    // body, and the shared fallback. All 32 combinations have a direct oracle.
    for mask in 0u8..32 {
        let gt = mask & 1 != 0;
        let gf = mask & 2 != 0;
        let bt = mask & 4 != 0;
        let bf = mask & 8 != 0;
        let fallback = mask & 16 != 0;
        let consume = "call accepts(from: result)";
        let guard = |uses: bool| if uses { consume } else { "flag" };
        let body = |uses: bool| {
            if uses {
                "when call accepts(from: result) then 42 otherwise 0"
            } else {
                "42"
            }
        };
        let source = format!(
            "type Fault is either\n  Missing\ndef accepts(from result of Outcome of Int because Fault) ret Bool =\n  return when result\n    is perfect with value then\n      yield value > 0\n    is imperfect with reason then\n      yield false\ndef choose(value of Bool, flag of Bool) ret Int =\n  let result as Outcome of Int because Fault be perfect with 42\n  return when value\n    is true where {} then\n      yield {}\n    is false where {} then\n      yield {}\n    otherwise\n      yield {}\n",
            guard(gt),
            body(bt),
            guard(gf),
            body(bf),
            body(fallback)
        );
        let source = SourceStore::default()
            .add(
                "guard-path-matrix.rava",
                source.as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let checked = rava_compiler::compile(&source);
        let expected = (gt || (bt && fallback)) && (gf || (bf && fallback));
        assert_eq!(
            checked.is_ok(),
            expected,
            "mask {mask:05b}: {:?}",
            checked.err()
        );
    }
}

#[test]
fn guard_preserves_prior_class_true() {
    let result = check("guard_preserves_prior_class_true");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_preserves_prior_class_false() {
    let result = check("guard_preserves_prior_class_false");
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn guard_preserves_unconsumed_other_class() {
    assert_eq!(
        check("guard_preserves_unconsumed_other_class").unwrap_err()[0].code,
        "E_UNCONSUMED_RESULT"
    );
}
