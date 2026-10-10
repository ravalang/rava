#!/usr/bin/env python3
"""Small source-to-native regression gate for routine Cargo/CI verification."""
from __future__ import annotations
import argparse
import json
from pathlib import Path
import sys
import tempfile
from typing import List, Optional, Sequence
from native_qualification import Qualification, SourceCase, SEED, curated_cases, run_command
from numeric_qualification import numeric_cases
from value_qualification import value_cases
from matching_qualification import matching_cases
from repeat_qualification import repeat_cases
from record_qualification import record_cases
from variant_qualification import variant_cases
from functional_acceptance import FunctionalQualification, canonical_cases, functional_cases
from option_outcome_qualification import builtin_cases
from outcome_flow_qualification import cases as outcome_flow_cases
from narrative_cases import all_cases as narrative_cases, canonical_cases as canonical_narrative_cases, PROFILE as NARRATIVE_PROFILE



NARRATIVE_SMOKE_NAMES = (
    'validation_exposes_checked_value', 'violation_retains_original_subject',
    'assessment_concerns_minus1', 'assessments_different_subjects',
    'unconsumed_assessment', 'quantifier_over100',
    'query_sort_stable_ascending', 'query_sort_stable_descending',
    'query_group_first_occurrence', 'query_group_items_in_source_order',
    'dictionary_last_duplicate_value', 'dictionary_equal_ignores_insertion_order',
    'dictionary_checked_first_duplicate', 'dictionary_structural_set_keys',
    'query_function_reference_binder_boundary',
    'count_threshold_propagates_before_population',
    'selector_one_first', 'selector_one_ambiguous', 'selector_one_huge_index',
    'selector_invalid_negative_index', 'selector_shared_value_is_still_two_matches',
    'selector_replacement_keeps_original', 'selector_replacement_missing',
    'codec_string', 'codec_wrong', 'tree_validation_records_schema_identity',
    'tree_validation_keeps_schema_failure', 'tree_finite_decimal_exact',
    'tree_nonterminating_decimal_rejected', 'validated_tree_constructor_is_opaque',
)


def narrative_smoke_cases() -> List[SourceCase]:
    available = {case.name: case for case in narrative_cases()}
    fixture = Path(__file__).resolve().parents[1] / "docs/spec/v0.1/conformance/narrative-predicates.json"
    predicates = [
        SourceCase(row["name"], row["source"].encode("utf-8"),
                   profile=NARRATIVE_PROFILE, output=row["expected_output"] + "\n")
        for row in json.loads(fixture.read_text()) if "expected_output" in row
    ]
    return canonical_narrative_cases()+[available[name] for name in NARRATIVE_SMOKE_NAMES]+predicates


def smoke_cases() -> List[SourceCase]:
    selected = [
        "forty_two", "large_multiplication", "reordered_labels", "short_circuit_and",
        "tail_accumulator", "return_type", "number_exact_sum", "number_no_mixed_addition",
        "string_unicode_boundaries", "pipeline_restores_subject", "pipeline_number_conversion",
        "pipeline_final_tail_call",
        "match_bool", "match_guard", "match_mixed_return", "match_tail", "match_incomplete",
        "repeat_count", "repeat_exact_number", "repeat_nested", "repeat_tail_finish", "repeat_next_type",
        "record_render", "record_shared_child_return", "record_guarded_fields", "record_counter", "record_nominal_mismatch",
        "variant_dispatch_value", "variant_guard_fallback", "variant_tree", "variant_pipeline_returns_early", "variant_state_changes_case", "variant_incomplete",
    ]
    available = {case.name: case for case in curated_cases()+numeric_cases()+value_cases()+matching_cases()+repeat_cases()+record_cases()+variant_cases()}
    functional = {case.name: case for case in functional_cases()+builtin_cases()}
    complete = [
        'alias_forward_chain', 'generic_record_constructor_context', 'generic_unused_body_type_error',
        'generic_local_reference_is_monomorphic', 'closure_internal_label_hygiene_capture0',
        'closure_nested_returns', 'closure_nested_data_equality', 'foreach_skip_from_nested_repeat',
        'division_zero_outcome', 'propagation_respects_written_argument_order', 'outcome_unused_inside_closure',
        'option_later_local_constraint', 'outcome_later_reason_constraint', 'propagate_different_success_type',
        'outcome_unused_on_one_return_path',
    ]
    reviewed = {case.name: case for case in outcome_flow_cases()}
    flow = ['flow_pipeline_initial_perfect', 'flow_pipeline_stage_imperfect',
            'flow_guard_wildcard_false', 'flow_guard_all_bool_false', 'flow_guard_preserves_prior_class_true',
            'flow_guard_refutable_bypass_boolean']
    return [available[name] for name in selected]+canonical_cases()+[functional[name] for name in complete]+[reviewed[name] for name in flow]+narrative_smoke_cases()


def run(compiler: Path, runtime: Path, report: Path):
    q = FunctionalQualification(compiler,runtime,report,profile=NARRATIVE_PROFILE,timeout=60,reference=True,
                      seed=SEED,generated=0,malformed=0)
    if not q.compiler.is_file() or not q.runtime.is_file():
        raise ValueError("build the compiler and runtime before native smoke tests")
    with tempfile.TemporaryDirectory(prefix="rava smoke ") as directory:
        q.root=Path(directory)
        for case in smoke_cases():
            q.source_test(case)
            q.reference_test(case)
    return q.write_report()


def cargo_artifacts(workspace: Path):
    result = run_command(["cargo", "metadata", "--no-deps", "--format-version", "1", "--frozen"],
                         cwd=workspace, timeout=20)
    problem = Qualification.process_problem(result)
    if problem:
        raise ValueError("Cargo artifact discovery failed: " + problem + ": " + result.stderr.strip())
    try:
        directory = Path(json.loads(result.stdout)["target_directory"]) / "debug"
    except (ValueError, KeyError, TypeError) as error:
        raise ValueError("Cargo metadata is missing its target directory") from error
    return directory / "rava", directory / "librava_runtime.a"


def main(arguments: Optional[Sequence[str]]=None)->int:
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler",type=Path)
    parser.add_argument("--runtime",type=Path)
    parser.add_argument("--report",type=Path,required=True)
    parser.add_argument("--workspace",type=Path,default=Path(__file__).resolve().parent.parent)
    args=parser.parse_args(arguments)
    if (args.compiler is None) != (args.runtime is None):
        parser.error("supply both compiler and runtime paths, or use workspace discovery")
    try:
        compiler, runtime = (args.compiler, args.runtime) if args.compiler is not None else cargo_artifacts(args.workspace)
        result=run(compiler,runtime,args.report)
    except (OSError,ValueError) as error:
        print(f"native smoke: {error}",file=sys.stderr);return 2
    print(f"Rava native/reference smoke: {result['counts']}")
    return 0 if result['success'] else 1


if __name__=='__main__':sys.exit(main())
