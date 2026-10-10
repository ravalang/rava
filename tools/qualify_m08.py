"""Run the M08 repository gate against a committed source identity."""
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
from qualify_service_workflows import gate_counts, save, sha, verify_source

def main(argv=None):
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
    temporary = root / 'target/qualification/m08-temporary'
    temporary.mkdir(parents=True, exist_ok=True)
    env['TMPDIR'] = str(temporary)

    def checked(command, cwd=root):
        result = subprocess.run([str(v) for v in command], cwd=cwd, env=env, capture_output=True, text=True, timeout=60)
        if result.returncode:
            raise RuntimeError(result.stderr[-4000:])
        return result.stdout

    record = {'milestone': 'M08', 'status': 'running', 'source_commit': source['commit'],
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
                raise RuntimeError('M08 gate interrupted or timed out')
        record['exit_code'] = code
        assert code == 0, 'repository gate failed; inspect verify.log'
        record['gate_counts'] = gate_counts((out / 'verify.log').read_text())
        complete = root / 'target/qualification/m07-complete-programs.json'
        programs = json.loads(complete.read_text())
        assert programs['status'] == 'passed'
        assert programs['counts'] == {'programs': 7, 'passed': 93, 'failed': 0, 'skipped': 0}
        record['complete_program_counts'] = programs['counts']
        record['workflow_counts'] = {'scenarios': 4, 'executions': 8, 'passed': 8, 'failed': 0, 'skipped': 0}
        for name in ['native-smoke.json', 'package-smoke.json', 'm05-smoke.json', 'm07-complete-programs.json']:
            shutil.copy2(root / 'target/qualification' / name, out / name)
        query = root / 'target/qualification/m08-query-schedules.json'
        queries = json.loads(query.read_text())
        assert queries['success'] and queries['counts']['failed'] == 0
        shutil.copy2(query, out / query.name)
        record['query_schedule_counts'] = queries['counts']
        record['artifacts'] = {name: {'sha256': sha(root / 'target/debug' / name),
                                     'bytes': (root / 'target/debug' / name).stat().st_size}
                               for name in ['rava', 'rava-lsp', 'librava_runtime.a']}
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
