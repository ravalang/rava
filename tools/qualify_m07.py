"""Run the M07 repository gate against a committed source identity."""
from __future__ import annotations
import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import platform
import shutil
import signal
import subprocess
import sys
from qualify_service_workflows import gate_counts, save, sha, verify_source, workflow_counts
from complete_programs import MEETING_CASES


def complete_workflow_counts(report):
    rows = [row for row in report['results'] if row.get('program') == 'meeting-delivery'
            and ('case' in row or 'engine' in row)]
    if any('case' not in row or 'engine' not in row for row in rows):
        raise ValueError('incomplete complete-program workflow execution')
    counts = workflow_counts(rows, len(MEETING_CASES))
    if {row['case'] for row in rows} != set(MEETING_CASES):
        raise ValueError('unexpected complete-program workflow scenarios')
    return counts

def main(argv=None, *, milestone='M07'):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--workspace', type=Path, default=Path.cwd())
    parser.add_argument('--source-manifest', type=Path, required=True)
    parser.add_argument('--report-dir', type=Path, required=True)
    parser.add_argument('--timeout', type=int, default=2400)
    a = parser.parse_args(argv)
    root = a.workspace.resolve()
    out = a.report_dir.resolve()
    if out.exists():
        raise ValueError('choose an absent qualification directory')
    source = json.loads(a.source_manifest.read_text())
    verify_source(root, source)
    out.mkdir(parents=True)
    env = {**os.environ, 'CARGO_NET_OFFLINE': 'true', 'CARGO_BUILD_JOBS': '1',
           'CARGO_INCREMENTAL': '0', 'CARGO_PROFILE_DEV_DEBUG': '0',
           'CARGO_PROFILE_TEST_DEBUG': '0', 'RUST_TEST_THREADS': '1',
           'PYTHON': sys.executable, 'PYTHONDONTWRITEBYTECODE': '1',
           'CARGO_TARGET_DIR': str(root / 'target')}
    temporary = root / f'target/qualification/{milestone.lower()}-temporary'
    temporary.mkdir(parents=True, exist_ok=True)
    env['TMPDIR'] = str(temporary)

    def checked(command, cwd=root):
        result = subprocess.run([str(v) for v in command], cwd=cwd, env=env, capture_output=True, text=True, timeout=60)
        if result.returncode:
            raise RuntimeError(result.stderr[-4000:])
        return result.stdout

    record = {'milestone': milestone, 'status': 'running', 'source_commit': source['commit'],
              'source_manifest_sha256': sha(a.source_manifest),
              'started_at': datetime.now(timezone.utc).isoformat(),
              'platform': platform.platform(), 'machine': platform.machine(),
              'command': ['cargo', 'xtask', 'verify'],
              'toolchain': checked(['rustc', '-Vv']), 'cargo': checked(['cargo', '-V']),
              'clang': checked([env.get('RAVA_CLANG', 'clang'), '--version']),
              'python': platform.python_version(),
              'environment': {k: env[k] for k in ['CARGO_NET_OFFLINE', 'CARGO_BUILD_JOBS', 'CARGO_INCREMENTAL', 'CARGO_PROFILE_DEV_DEBUG', 'CARGO_PROFILE_TEST_DEBUG', 'CARGO_TARGET_DIR', 'RUST_TEST_THREADS', 'PYTHON', 'TMPDIR', 'RAVA_CLANG'] if k in env}}
    save(out / 'run.json', record)
    try:
        with (out / 'verify.log').open('wb') as log:
            process = subprocess.Popen(record['command'], cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
            try:
                code = process.wait(timeout=a.timeout)
            except (subprocess.TimeoutExpired, KeyboardInterrupt):
                os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()
                raise RuntimeError(f'{milestone} gate interrupted or timed out')
        record['exit_code'] = code
        assert code == 0, 'repository gate failed; inspect verify.log'
        record['gate_counts'] = gate_counts((out / 'verify.log').read_text())
        complete = root / 'target/qualification/m07-complete-programs.json'
        programs = json.loads(complete.read_text())
        assert programs['status'] == 'passed'
        assert programs['counts'] == {'programs': 7, 'passed': 93, 'failed': 0, 'skipped': 0}
        record['complete_program_counts'] = programs['counts']
        record['workflow_counts'] = complete_workflow_counts(programs)
        for name in ['native-smoke.json', 'package-smoke.json', 'm05-smoke.json', 'm07-complete-programs.json']:
            shutil.copy2(root / 'target/qualification' / name, out / name)
        query = root / 'target/qualification/m08-query-schedules.json'
        queries = json.loads(query.read_text())
        assert queries['success'] and queries['counts']['failed'] == 0
        shutil.copy2(query, out / query.name)
        record['query_schedule_counts'] = queries['counts']
        for name in ('editor.json', 'typed-properties.json'):
            original = root / 'target/qualification' / name
            result = json.loads(original.read_text())
            assert result.get('status') == 'passed' or result.get('success') is True, name
            shutil.copy2(original, out / name)
        record['typed_property_counts'] = json.loads((out / 'typed-properties.json').read_text())['counts']
        pair = out / 'pair'
        pair.mkdir()
        record['artifacts'] = {}
        for name in ['rava', 'rava-lsp', 'librava_runtime.a']:
            original = root / 'target/debug' / name
            target = pair / name
            shutil.copy2(original, target)
            assert sha(original) == sha(target)
            record['artifacts'][name] = {'path': str(target.relative_to(out)), 'sha256': sha(target), 'bytes': target.stat().st_size}
        binary = pair / 'tree-walk'
        checked([pair / 'rava', 'build', root / 'examples/complete/tree-walk.rava', '-o', binary])
        expected = 'Traversal { leaves: [2, 5, 7], count: 3, total: 14 }\n'
        assert checked([binary], pair) == expected
        record['standalone'] = {'output': expected, 'magic': binary.read_bytes()[:4].hex(), 'sha256': sha(binary)}
        record['artifacts']['tree-walk'] = {'path': str(binary.relative_to(out)), 'sha256': sha(binary), 'bytes': binary.stat().st_size}
        record['source_files_checked'] = verify_source(root, source)
        record['status'] = 'passed'
    except Exception as error:
        record.update(status='failed', error=str(error) or repr(error))
    record['finished_at'] = datetime.now(timezone.utc).isoformat()
    record['records'] = {p.name: sha(p) for p in out.iterdir() if p.is_file() and p.name != 'run.json'}
    save(out / 'run.json', record)
    print(json.dumps({k: record[k] for k in ['status', 'source_commit', 'gate_counts', 'complete_program_counts', 'error'] if k in record}, indent=2), flush=True)
    return 0 if record['status'] == 'passed' else 1

if __name__ == '__main__':
    raise SystemExit(main())
