"""Compare Clang O0/O2 with paired samples and a fixed decision rule: O2 is adopted only without
an execution or peak-memory regression above 10%."""
from __future__ import annotations
import argparse
from datetime import datetime, timezone
import json
import math
from pathlib import Path
import platform
import shutil
import sys
import time
from benchmark import (CORPUS, WARMUPS, SAMPLES, STORAGE_LIMIT, clean_env, digest,
                       require_output, retained_size, run_process, save, sha,
                       source_identity, summarize, text_command)


def order(index):
    return ['O0', 'O2'] if index % 2 == 0 else ['O2', 'O0']


def decision(cases):
    if {case['id'] for case in cases} != {name for name, _, _ in CORPUS}:
        raise ValueError('optimization comparison corpus incomplete')
    failures, ratios, distinct = [], [], False
    for case in cases:
        a, b = (case['variants'][name] for name in ['O0', 'O2'])
        for variant in [a, b]:
            for phase in ['build', 'execute']:
                if len(variant[phase]['samples']) != SAMPLES:
                    raise ValueError('optimization comparison samples incomplete')
        x, y = a['execute'], b['execute']
        if case['id'] in ('tail-sum', 'record-counter'):
            ratios.append(y['median_ns'] / x['median_ns'])
            distinct |= x['median_ns'] - y['median_ns'] > 2 * (x['mad_ns'] + y['mad_ns'])
        if y['median_ns'] - x['median_ns'] > max(x['median_ns'] * .10, 2_000_000):
            failures.append(case['id'] + ': execution regression')
        ax = max(s['peak_rss_bytes'] for s in x['samples'])
        by = max(s['peak_rss_bytes'] for s in y['samples'])
        if by - ax > max(ax * .10, 2 * 1024 * 1024):
            failures.append(case['id'] + ': peak RSS regression')
        x, y = a['build']['median_ns'], b['build']['median_ns']
        if y - x > max(x, 250_000_000):
            failures.append(case['id'] + ': build cost regression')
    ratio = math.sqrt(math.prod(ratios))
    if ratio > .95: failures.append('sustained workloads improve less than 5%')
    if not distinct: failures.append('improvement does not exceed twice the combined MAD')
    return {'adopt_O2': not failures, 'sustained_geomean_ratio': ratio,
            'sustained_improvement_percent': (1 - ratio) * 100, 'failures': failures}


def wrapper(path, clang, level):
    text = ('#!' + sys.executable + '\nimport os, sys\n'
            'args = sys.argv[1:]\n'
            'if "-x" in args and args[args.index("-x") + 1] == "ir":\n'
            '    args = [v for v in args if v not in ("-O0", "-O1", "-O2", "-O3", "-Os", "-Oz")]\n'
            '    args.insert(0, ' + repr('-' + level) + ')\n'
            'os.execv(' + repr(clang) + ', [' + repr(clang) + '] + args)\n')
    path.write_text(text)
    path.chmod(0o755)


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--workspace', type=Path, required=True)
    p.add_argument('--source-manifest', type=Path)
    p.add_argument('--compiler', type=Path, required=True)
    p.add_argument('--runtime', type=Path, required=True)
    p.add_argument('--output', type=Path, required=True)
    a = p.parse_args(argv)
    root, out = a.workspace.resolve(), a.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    env = clean_env()
    record = {'status': 'running', 'started_at': datetime.now(timezone.utc).isoformat(),
              'cases': [], 'platform': platform.platform(), 'runner_sha256': sha(__file__),
              'runner_dependencies': {name: sha(sys.modules[name].__file__) for name in ['benchmark', 'complete_programs']}}
    save(out / 'report.json', record)
    try:
        identity = source_identity(root, a.source_manifest)
        save(out / 'source.json', identity)
        record['source'] = {k: v for k, v in identity.items() if k != 'files'}
        compiler, runtime = a.compiler.resolve(), a.runtime.resolve()
        record['artifacts'] = {str(path): sha(path) for path in [compiler, runtime]}
        env['RAVA_RUNTIME_LIB'] = str(runtime)
        clang = shutil.which(env.get('RAVA_CLANG', 'clang'))
        if clang is None: raise ValueError('Clang missing')
        record['clang'] = text_command([clang, '--version'], root, env)
        record['plan'] = {'warmups': WARMUPS, 'samples': SAMPLES, 'order': 'alternating O0/O2',
                          'criterion': 'no regression above 10%', 'flags': ['-O0', '-O2']}
        binaries = out / 'binaries'; binaries.mkdir()
        wrappers = {}
        for level in ['O0', 'O2']:
            path = out / ('clang-' + level)
            wrapper(path, clang, level)
            wrappers[level] = path
        deadline = time.monotonic() + 1800

        def invoke(command, path, extra=None):
            remaining = deadline - time.monotonic()
            if remaining <= 0 or retained_size(out) >= STORAGE_LIMIT - 1024 * 1024:
                raise ValueError('comparison campaign limit exceeded')
            return run_process(command, root, {**env, **(extra or {})}, path, min(180, remaining))

        for name, relative, expected in CORPUS:
            source = root / relative
            _, raw, err = invoke([compiler, 'reference', source, '--json'], out / name / 'reference')
            data = json.loads(raw)
            if err or not data['success']: raise ValueError('reference failed')
            require_output(data['output'].encode(), expected)
            case = {'id': name, 'source_sha256': sha(source), 'variants': {}}
            record['cases'].append(case)
            for level in ['O0', 'O2']:
                case['variants'][level] = {phase: {'samples': [], 'warmups': []} for phase in ['build', 'execute']}
            for phase in ['build', 'execute']:
                for index in range(WARMUPS + SAMPLES):
                    for level in order(index):
                        binary = binaries / (name + '-' + level)
                        if phase == 'build':
                            if binary.exists(): binary.unlink()
                            command = [compiler, 'build', source, '-o', binary]
                        else: command = [binary]
                        sample, raw, err = invoke(command, out / name / phase / str(index) / level,
                                                  {'RAVA_CLANG': str(wrappers[level])})
                        sample['iterations'] = 1
                        if err: raise ValueError('unexpected stderr')
                        if phase == 'execute': require_output(raw, expected)
                        elif raw: raise ValueError('unexpected build stdout')
                        case['variants'][level][phase]['warmups' if index < WARMUPS else 'samples'].append(sample)
                        save(out / 'report.json', record)
                for level in ['O0', 'O2']:
                    row = case['variants'][level][phase]
                    row.update(summarize(row['samples']))
            for level in ['O0', 'O2']:
                binary = binaries / (name + '-' + level)
                case['variants'][level]['binary'] = {'sha256': sha(binary), 'bytes': binary.stat().st_size}
                binary.unlink()
            print(name + ': ' + ', '.join(level + '=' + str(round(case['variants'][level]['execute']['median_ns']/1e6, 3)) + ' ms' for level in ['O0', 'O2']), flush=True)
        if source_identity(root, a.source_manifest) != identity: raise ValueError('source changed')
        for path, expected in record['artifacts'].items():
            if sha(path) != expected: raise ValueError('artifact changed')
        record.update(status='passed', decision=decision(record['cases']))
    except (Exception, KeyboardInterrupt) as error:
        record.update(status='failed', error=str(error) or type(error).__name__)
    finally:
        if (out / 'binaries').is_dir():
            for path in (out / 'binaries').iterdir():
                if path.is_file(): path.unlink()
        record['finished_at'] = datetime.now(timezone.utc).isoformat()
        save(out / 'report.json', record)
    print(json.dumps({k: record[k] for k in ['status', 'decision', 'error'] if k in record}, indent=2), flush=True)
    return 0 if record['status'] == 'passed' else 1


if __name__ == '__main__': raise SystemExit(main())
