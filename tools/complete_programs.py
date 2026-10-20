"""Qualify the seven M07 programs through the public tools and local service peers."""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import signal
import subprocess
import tempfile
from datetime import datetime, timezone
from native_smoke import cargo_artifacts
from m06_campaign import ProcessScope, execute_process

PURE = {
    'tree-walk': 'Traversal { leaves: [2, 5, 7], count: 3, total: 14 }\n',
    'exact-finance': 'perfect(Invoice { subtotal: 68.97, tax: 5.17275, total: 74.14275, installment: RoundingReceipt { original: 24.71425, rounded: 24.71 } })\n',
    'tiny-parser': 'perfect(ParserReport { value: 64, malformed_rejected: true })\n',
    'collection-report': 'CollectionReport { grouped: [RegionalReport { region: "East", total: 3 }, RegionalReport { region: "West", total: 12 }], priorities: [("East", 2), ("West", 3)], regions: ["East", "West"] }\n',
    'team-validation': '[Review { accepted: true, administrators: [1, 2, 3], explanation: "Three distinct administrators verified" }, Review { accepted: false, administrators: [1, 2], explanation: "valid team: a valid team must have at least 3 administrators; it has 2 (distinct values)." }]\n',
}
NAMES = [*PURE, 'file-transform', 'meeting-delivery']
MEETING_CASES = ['success-api', 'speech-partial', 'save-exists', 'mail-rate']
MEETING_TEST = 'complete_meeting_delivery_uses_local_peers_and_retains_results'
HARNESS_TIMEOUT_SECONDS = 180

def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()

def normalize(value):
    if isinstance(value, dict):
        return {k: 'source.rava' if k == 'source' else normalize(v) for k, v in value.items()}
    if isinstance(value, list):
        return [normalize(v) for v in value]
    return value

def environments(runtime):
    # Cargo retains the invoking build configuration, including package identity
    # and rustc flags. Executed Rava programs receive the bounded application env.
    cargo_env = {**os.environ, 'CARGO_NET_OFFLINE': 'true'}
    application_env = {k: os.environ[k] for k in [
        'PATH', 'HOME', 'LANG', 'LC_ALL', 'TMPDIR', 'RAVA_CLANG', 'SDKROOT',
        'RUSTUP_HOME', 'CARGO_HOME', 'CARGO_TARGET_DIR', 'CARGO_BUILD_JOBS',
        'CARGO_INCREMENTAL', 'CARGO_PROFILE_DEV_DEBUG', 'CARGO_PROFILE_TEST_DEBUG',
        'RUST_TEST_THREADS',
    ] if k in os.environ}
    application_env.update(CARGO_NET_OFFLINE='true', RAVA_RUNTIME_LIB=str(runtime))
    return cargo_env, application_env


def meeting_executable(log, root):
    manifest = (root / 'crates/rava-cli/Cargo.toml').resolve()
    executables = []
    finished = []
    for line in log.splitlines():
        if not line.startswith('{'):
            continue  # Cargo's progress messages are on the merged stderr stream.
        message = json.loads(line)
        if message.get('reason') == 'build-finished':
            finished.append(message.get('success'))
        if (message.get('reason') == 'compiler-artifact'
                and message.get('target', {}).get('name') == 'service_workflows'
                and message.get('target', {}).get('kind') == ['test']
                and message.get('profile', {}).get('test') is True
                and Path(message.get('manifest_path', '')).resolve() == manifest):
            executable = message.get('executable')
            if not isinstance(executable, str) or not executable:
                raise ValueError('Cargo omitted the service_workflows executable')
            executables.append(Path(executable))
    if finished != [True] or len(executables) != 1:
        raise ValueError('Cargo must report one successful build and one service_workflows executable')
    executable = executables[0]
    if not executable.is_absolute() or not executable.is_file() or not os.access(executable, os.X_OK):
        raise ValueError('Cargo service_workflows executable is unavailable')
    return executable


def logged_harness_stage(command, log, root, environment, row, scope=None):
    row.update(command=[str(value) for value in command], timeout_seconds=HARNESS_TIMEOUT_SECONDS)
    try:
        code, interrupted = execute_process(
            row['command'], log, root, environment, HARNESS_TIMEOUT_SECONDS, scope)
        row.update(exit_code=code, timed_out=interrupted)
    finally:
        row['log'] = log.read_text() if log.exists() else ''
    if interrupted:
        raise TimeoutError(f'meeting harness stage interrupted or exceeded {HARNESS_TIMEOUT_SECONDS} seconds')
    if code != 0:
        raise RuntimeError(row['log'][-4000:])


def run_meeting_harness(root, temporary, cargo_env, application_env, record):
    scope = ProcessScope()
    previous = {}
    try:
        for number in (signal.SIGINT, signal.SIGTERM):
            previous[number] = signal.signal(number, lambda _number, _frame: scope.cancel())
        # Build preparation and test execution each retain the existing 180-second
        # bound. Match the gate's workspace feature unification: selecting only
        # the CLI can rebuild its bin and invalidate concurrently frozen products.
        build = record['meeting_harness_build'] = {}
        logged_harness_stage(
            ['cargo', 'test', '--workspace', '--all-targets', '--frozen',
             '--no-run', '--message-format=json'],
            temporary / 'meeting-build.log', root, cargo_env, build, scope)
        executable = meeting_executable(build['log'], root)
        identity = sha(executable)
        build.update(executable=str(executable), executable_sha256=identity)
        evidence = temporary / 'meeting.jsonl'
        execution = record['meeting_harness'] = {'executable_sha256': identity}
        logged_harness_stage(
            [executable, MEETING_TEST, '--exact'], temporary / 'meeting.log', root,
            {**application_env, 'RAVA_COMPLETE_MEETING_EVIDENCE': str(evidence)}, execution, scope)
        if sha(executable) != identity:
            raise ValueError('meeting harness executable changed during execution')
        return [json.loads(line) for line in evidence.read_text().splitlines()]
    finally:
        for number, handler in previous.items():
            signal.signal(number, handler)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--workspace', type=Path, default=Path(__file__).resolve().parent.parent)
    parser.add_argument('--report', type=Path, required=True)
    a = parser.parse_args(argv)
    root = a.workspace.resolve()
    report = a.report.resolve()
    report.parent.mkdir(parents=True, exist_ok=True)
    compiler, runtime = cargo_artifacts(root)
    sources = root / 'examples/complete'
    source_hashes = {name: sha(sources / (name + '.rava')) for name in NAMES}
    rows = []
    record = {'status': 'running', 'started_at': datetime.now(timezone.utc).isoformat(),
              'platform': platform.platform(), 'machine': platform.machine(),
              'programs': NAMES, 'source_sha256': source_hashes,
              'compiler_sha256': sha(compiler), 'runtime_sha256': sha(runtime),
              'runner_sha256': sha(__file__), 'results': rows}
    cargo_env, env = environments(runtime)

    def save():
        temp = report.with_suffix('.tmp')
        temp.write_text(json.dumps(record, indent=2, ensure_ascii=False) + '\n')
        temp.replace(report)

    def run(name, stage, args, cwd, expected=None, extra_env=None, inspect=None):
        row = {'program': name, 'stage': stage, 'command': [str(v) for v in args]}
        rows.append(row)
        try:
            result = subprocess.run(row['command'], cwd=cwd, env={**env, **(extra_env or {})},
                                    capture_output=True, text=True, timeout=180)
            row.update(exit_code=result.returncode, stdout=result.stdout, stderr=result.stderr)
            assert result.returncode == 0, result.stderr[-3000:]
            assert not result.stderr, result.stderr[-3000:]
            if expected is not None:
                assert result.stdout == expected, ('output mismatch', expected, result.stdout)
            if inspect:
                inspect(result.stdout, row)
            row['status'] = 'passed'
            return result.stdout
        except Exception as error:
            row.update(status='failed', error=str(error))
            raise
        finally:
            save()

    save()
    try:
        with tempfile.TemporaryDirectory(prefix='rava complete ') as temporary:
            tmp = Path(temporary)
            for name in NAMES:
                source = sources / (name + '.rava')
                raw = source.read_bytes()
                work = tmp / name
                work.mkdir()
                relocated = work / 'relocated'
                relocated.mkdir()
                copied = relocated / source.name
                copied.write_bytes(raw)
                run(name, 'syntax-and-check', [compiler, 'check', source, '--json'], work,
                    inspect=lambda text, row: row.update(diagnostics=json.loads(text)['diagnostics']))
                explanation = json.loads(run(name, 'explain-json', [compiler, 'explain', source, '--json'], work))
                assert explanation['verified'] and explanation['facts']
                for fact in explanation['facts']:
                    assert 0 <= fact['source_start'] <= fact['source_end'] <= len(raw)
                    raw[fact['source_start']:fact['source_end']].decode('utf-8')
                run(name, 'explain-human', [compiler, 'explain', source], work)
                formatted = run(name, 'format', [compiler, 'format', source, '--stdout'], work)
                formatted_file = work / source.name
                formatted_file.write_text(formatted)
                run(name, 'format-idempotence', [compiler, 'format', formatted_file, '--stdout'], work, formatted)
                run(name, 'formatted-check', [compiler, 'check', formatted_file], work)
                relocated_json = json.loads(run(name, 'relocated-source-explain', [compiler, 'explain', copied, '--json'], work))
                for key in ['facts', 'calls', 'queries', 'exits']:
                    assert normalize(explanation[key]) == normalize(relocated_json[key]), key
                binary = work / 'program'
                run(name, 'native-build', [compiler, 'build', source, '-o', binary], work)
                assert binary.is_file()
                if name in PURE:
                    run(name, 'reference', [compiler, 'reference', source], work, PURE[name])
                    run(name, 'formatted-reference', [compiler, 'reference', formatted_file], work, PURE[name])
                    run(name, 'native', [binary], work, PURE[name])
                    moved = relocated / 'program'
                    binary.rename(moved)
                    run(name, 'relocated-native', [moved], relocated, PURE[name],
                        inspect=lambda text, row: row.update(binary_sha256=sha(moved)))
                elif name == 'file-transform':
                    # The public launcher retains manifest/grant checks after relocation.
                    package = work / 'package'
                    package.mkdir()
                    shutil.copy2(source, package / source.name)
                    shutil.copy2(sources / 'file-transform.toml', package / 'rava.toml')
                    run(name, 'package-build', [compiler, 'build', '--manifest', package / 'rava.toml', '-o', package / 'program'], work)
                    moved = relocated / 'package'
                    package.rename(moved)
                    data = moved / 'data'
                    data.mkdir()
                    grants = ['--manifest', moved / 'rava.toml', '--grant', 'input=reader', '--grant', 'output=writer']
                    for scenario in ['success', 'missing-input', 'invalid-utf8', 'existing-output']:
                        for engine in ['reference', 'native']:
                            for p in data.iterdir():
                                p.unlink()
                            incoming = b'Ol\xc3\xa1 equipa'
                            if scenario == 'invalid-utf8':
                                incoming = b'\xff'
                            if scenario != 'missing-input':
                                (data / 'input.txt').write_bytes(incoming)
                            if scenario == 'existing-output':
                                (data / 'output.txt').write_bytes(b'original')
                            def inspect(text, row):
                                output = data / 'output.txt'
                                if scenario == 'success':
                                    expected = b'Processed: ' + incoming + b'\nVerified\n'
                                    assert output.read_bytes() == expected
                                    assert text.startswith('perfect(') and 'Durable' in text
                                    for content in [b'Processed: ' + incoming, expected]:
                                        assert hashlib.sha256(content).hexdigest() in text
                                    row.update(saved_utf8=expected.decode(), saved_sha256=sha(output))
                                else:
                                    assert text.startswith('imperfect(')
                                    assert {'missing-input': '.Read', 'invalid-utf8': '.Decode', 'existing-output': '.Write'}[scenario] in text
                                    if scenario == 'existing-output':
                                        assert output.read_bytes() == b'original'
                                    else:
                                        assert not output.exists()
                                if scenario != 'missing-input':
                                    assert (data / 'input.txt').read_bytes() == incoming
                            command = [compiler, 'reference', *grants] if engine == 'reference' else [moved / 'program', *grants]
                            run(name, scenario + '-' + engine, command, relocated, inspect=inspect)
                assert source.read_bytes() == raw

            # Existing Rust fixture hosts provide bounded loopback HTTP peers and a
            # native embedding with ordinary checked capabilities and relocation.
            meeting = run_meeting_harness(root, tmp, cargo_env, env, record)
            assert {(r['case'], r['engine']) for r in meeting} == {(c, e) for c in MEETING_CASES for e in ['native', 'reference']}
            assert len(meeting) == 8
            for row in meeting:
                assert row['status'] == 'passed' and row['source_sha256'] == [source_hashes['meeting-delivery']], ('meeting source identity', row)
                rows.append({'program': 'meeting-delivery', 'stage': row['case'] + '-' + row['engine'], **row})
        assert source_hashes == {name: sha(sources / (name + '.rava')) for name in NAMES}
        assert sha(compiler) == record['compiler_sha256'] and sha(runtime) == record['runtime_sha256']
        record['status'] = 'passed'
    except Exception as error:
        record.update(status='failed', error=str(error) or repr(error))
    record.update(finished_at=datetime.now(timezone.utc).isoformat(),
                  counts={'programs': 7, 'passed': sum(r.get('status') == 'passed' for r in rows),
                          'failed': sum(r.get('status') == 'failed' for r in rows) + int(record['status'] == 'failed' and not any(r.get('status') == 'failed' for r in rows)), 'skipped': 0})
    save()
    print('M07 complete programs:', record['counts'], record.get('error', ''), flush=True)
    return 0 if record['status'] == 'passed' else 1

if __name__ == '__main__':
    raise SystemExit(main())
