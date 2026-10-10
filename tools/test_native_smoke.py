"""Registration and setup checks for the routine native compiler gate."""
from contextlib import redirect_stderr
import io
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from native_smoke import main,smoke_cases,cargo_artifacts,narrative_smoke_cases
from native_qualification import ProcessResult


class NativeSmokeTests(unittest.TestCase):
    def test_covers_values_calls_pipelines_and_rejections(self):
        selected=smoke_cases()
        narrative=narrative_smoke_cases()
        narrative_names={case.name for case in narrative}
        self.assertEqual(len(narrative),44)
        self.assertEqual(len(selected),62+len(narrative))
        self.assertEqual(len({case.name for case in selected}),len(selected))
        cases=[case for case in selected if case.name not in narrative_names]
        self.assertEqual(len(cases),62)
        self.assertEqual(len({case.name for case in cases}),62)
        self.assertEqual(sum(case.diagnostic is not None for case in cases),12)
        self.assertEqual(sum(case.output is not None for case in cases),50)
        self.assertEqual({case.profile for case in cases},{'scalar','m01','m02-numeric','m02-values','m02-matching','m02-repeat','m02-records','m02-variants','m02-functional-complete','m02-option-outcome'})

    def test_canonical_milestone_programs_are_in_the_routine_gate(self):
        from functional_acceptance import canonical_cases
        selected={case.name for case in smoke_cases()}
        self.assertTrue({case.name for case in canonical_cases()} <= selected)

    def test_outcome_flow_review_cases_stay_in_the_routine_gate(self):
        selected={case.name for case in smoke_cases()}
        self.assertTrue({'flow_pipeline_initial_perfect','flow_pipeline_stage_imperfect',
                         'flow_guard_wildcard_false','flow_guard_all_bool_false','flow_guard_preserves_prior_class_true',
                         'flow_guard_refutable_bypass_boolean'} <= selected)

    def test_narrative_stages_rules_and_tree_operations_are_in_the_gate(self):
        selected={case.name for case in narrative_smoke_cases()}
        self.assertTrue({'canonical_team_empty','canonical_team_three','canonical_team_duplicate',
                         'canonical_grouped_report','canonical_left_join','canonical_path_absent',
                         'validation_exposes_checked_value','unconsumed_assessment',
                         'query_sort_stable_descending','dictionary_checked_first_duplicate',
                         'selector_one_ambiguous','selector_replacement_keeps_original',
                         'codec_string','tree_validation_records_schema_identity'} <= selected)

    def test_narrative_comparisons_exercise_reached_and_skipped_operands(self):
        selected = {case.name: case.output for case in narrative_smoke_cases()}
        self.assertEqual(selected['narrative_shared_reached_operand'], 'true\n')
        self.assertEqual(selected['narrative_shared_first_guard_short_circuit'], 'false\n')
        self.assertEqual(selected['narrative_shared_later_guard_short_circuit'], 'false\n')

    def test_cargo_target_directory_supports_spaces(self):
        result = ProcessResult([], 0, '{"target_directory":"/tmp/custom target"}', "", 0)
        with patch("native_smoke.run_command", return_value=result):
            compiler,runtime = cargo_artifacts(Path("/tmp/project"))
        self.assertEqual(compiler,Path("/tmp/custom target/debug/rava"))
        self.assertEqual(runtime,Path("/tmp/custom target/debug/librava_runtime.a"))

    def test_cargo_discovery_failures_are_setup_errors(self):
        results = [ProcessResult([],1,"","metadata error",0),
                   ProcessResult([],0,"{}","",0),
                   ProcessResult([],0,"malformed","",0),
                   ProcessResult([],None,"","",0,launch_error="cargo absent")]
        for result in results:
            with self.subTest(result=result), patch("native_smoke.run_command",return_value=result):
                with self.assertRaises(ValueError):cargo_artifacts(Path("."))

    def test_explicit_artifact_paths_are_a_pair(self):
        with redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit) as error:
                main(["--compiler","rava","--report","report.json"])
        self.assertEqual(error.exception.code,2)

    def test_missing_artifacts_fail_setup(self):
        with tempfile.TemporaryDirectory() as directory,redirect_stderr(io.StringIO()):
            root=Path(directory)
            code=main(['--compiler',str(root/'missing'), '--runtime',str(root/'missing.a'), '--report',str(root/'report.json')])
            self.assertEqual(code,2)
            self.assertFalse((root/'report.json').exists())


if __name__=='__main__':unittest.main()
