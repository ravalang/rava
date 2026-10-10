"""Qualify sequential query fallback through native and reference execution."""
from __future__ import annotations
import argparse
from dataclasses import replace
from pathlib import Path
import re
import tempfile
from functional_acceptance import FunctionalQualification
from native_qualification import SEED, run_command
from native_smoke import cargo_artifacts
from narrative_cases import query_cases, PROFILE
from narrative_boundaries import runtime_cases

NAMES = {'query_sort_stable_ascending', 'query_sort_stable_descending',
         'query_group_first_occurrence', 'query_group_items_in_source_order',
         'query_inner_join_duplicates', 'query_left_join_duplicate_and_unmatched',
         'query_inner_join_empty_left', 'query_inner_join_empty_right',
         'query_keeps_outcomes', 'query_callbacks_pure'}


def parallel(source):
    return re.sub(rb'(\bfrom [^\n]* as [a-zA-Z_][a-zA-Z_0-9]*)(\n)', rb'\1 in parallel\2', source)


def run(compiler, runtime, report):
    q = FunctionalQualification(compiler, runtime, report, profile=PROFILE, timeout=60,
                                reference=True, seed=SEED, generated=0, malformed=0)
    with tempfile.TemporaryDirectory(prefix='rava query schedules ') as directory:
        q.root = Path(directory)
        selected = [case for case in query_cases() if case.name in NAMES]
        if {case.name for case in selected} != NAMES:
            raise ValueError('query schedule corpus incomplete')
        for case in selected:
            for current in [case, replace(case, name='parallel_' + case.name, source=parallel(case.source))]:
                q.source_test(current)
                q.reference_test(current)
        for case in runtime_cases():
            if not case.name.startswith(('query_', 'join_')):
                continue
            for requested in [False, True]:
                text = case.source.encode()
                if requested: text = parallel(text)
                source, executable = q.new_source(text)
                built = q.invoke(['build', source, '-o', executable])
                problem = q.process_problem(built)
                processes = [built]
                if not problem:
                    env = {**q.environment, **case.environment}
                    for engine, command in enumerate([[executable], [q.compiler, 'reference', source]]):
                        result = run_command(command, cwd=source.parent, environment=env, timeout=60)
                        processes.append(result)
                        problem = q.process_problem(result, case.code)
                        message = case.message
                        if not problem and (result.stdout != case.output or message not in result.stderr):
                            problem = 'query termination or output changed'
                        if problem: break
                q.release_executable(executable)
                q.record(('parallel_' if requested else '') + case.name, not problem,
                         category='query_termination', processes=processes, problem=problem,
                         source=text, rules=('R005', 'R039', 'R057'))
    return q.write_report()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--workspace', type=Path, default=Path(__file__).resolve().parent.parent)
    p.add_argument('--compiler', type=Path)
    p.add_argument('--runtime', type=Path)
    p.add_argument('--report', type=Path, required=True)
    a = p.parse_args()
    if bool(a.compiler) != bool(a.runtime): p.error('supply both compiler and runtime')
    compiler, runtime = (a.compiler, a.runtime) if a.compiler else cargo_artifacts(a.workspace)
    report = run(compiler, runtime, a.report)
    print('Rava query schedules:', report['counts'], flush=True)
    return 0 if report['success'] else 1


if __name__ == '__main__': raise SystemExit(main())
