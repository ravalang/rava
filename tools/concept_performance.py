#!/usr/bin/env python3
"""Qualify Design81 helper growth, selected collections and ordinary native costs."""
from __future__ import annotations
import argparse
import json
import math
from pathlib import Path
import platform
import shutil
import statistics
import sys
from benchmark import ProcessFailure, clean_env, digest, run_process, save, sha, source_identity, text_command

ROOT = Path(__file__).resolve().parent.parent
BASELINE = '9b7616c10f03e96cd96a83bcb9a5aaaaaae58617'
SIZES = (64, 128, 256)
REPEATS = (1, 32, 128)
NOMINALS = (1, 8, 32)
WARMUPS, SAMPLES = 2, 9
BOUNDS = dict(repeated_ir_ratio=6, sort_instruction_ratio=3,
              unique_instruction_ratio=5, ordinary_fraction=.10,
              ordinary_time_ns=2_000_000, ordinary_rss_bytes=2 * 1024 * 1024,
              scaling_ratio=6, scaling_ir_bytes=26_000_000, max_functions=1024)
WRAPPER = '''import hashlib,json,os,pathlib,subprocess,sys,time
args=sys.argv[1:]; row={"arguments":args}
for arg in args:
    if arg.endswith("module.ll"):
        data=pathlib.Path(arg).read_bytes()
        row["ir"]={"bytes":len(data),"sha256":hashlib.sha256(data).hexdigest(),"lines":data.count(b"\\n")}
started=time.perf_counter_ns()
result=subprocess.run([os.environ["RAVA_CONCEPT_CLANG"],*args])
row.update(elapsed_ns=time.perf_counter_ns()-started,exit_code=result.returncode)
with open(os.environ["RAVA_CONCEPT_LOG"],"a") as output: output.write(json.dumps(row)+"\\n")
if result.returncode < 0:
    import signal
    if -result.returncode not in (signal.SIGKILL,signal.SIGSTOP):
        signal.signal(-result.returncode,signal.SIG_DFL)
    os.kill(os.getpid(),-result.returncode)
sys.exit(result.returncode)
'''


def positive(value, name):
    if type(value) not in (int, float) or not math.isfinite(value) or value <= 0:
        raise ValueError(f'{name} must be a finite positive number')
    return value


def token(name='Token', key='token key'):
    return (f'closed type {name} has\n  rank of Int\n  serial of Int\n'
            f'  supports order using function {key}\n'
            f'def {key}(from value of {name}) ret Int =\n  return value.rank\n')


def repeated(count):
    text = token() + ('def main() ret Bool =\n'
        '  let left be Token {rank: 1, serial: 1}\n'
        '  let right be Token {rank: 1, serial: 2}\n')
    return text + ''.join(f'  let check{i} be left is right\n' for i in range(count)) + f'  return check{count-1}\n', 'true\n'


def nominal(count):
    text = ''.join(token(f'Token{i}', f'key{i}') for i in range(count))
    text += 'def main() ret Bool =\n'
    for i in range(count):
        text += (f'  let left{i} be Token{i} {{rank: 1, serial: 1}}\n'
                 f'  let right{i} be Token{i} {{rank: 1, serial: 2}}\n'
                 f'  let check{i} be left{i} is right{i}\n')
    return text + f'  return check{count-1}\n', 'true\n'


def collection(kind, count):
    if kind not in ('sort', 'unique') or count not in SIZES:
        raise ValueError('unsupported collection case')
    # Repeated ranks exercise stability; all-distinct uniqueness scans every prior key.
    values = [((count-i) % 7 if kind == 'sort' else count-i, i) for i in range(count)]
    text = token() + 'def main() ret List of Int =\n  let values be [\n'
    text += ',\n'.join(f'    Token {{rank: {rank}, serial: {serial}}}' for rank, serial in values)
    text += '\n  ]\n  return from values as value\n'
    text += '    then sort by value ascending\n' if kind == 'sort' else '    then unique by value\n'
    text += '    then transform each to value.serial as serial\n'
    expected = [serial for _, serial in sorted(values, key=lambda item: item[0])] if kind == 'sort' else list(range(count))
    return text, '[' + ', '.join(map(str, expected)) + ']\n'


def metrics(document):
    if document.get('verified') is not True or document.get('schema_version') != 1:
        raise ValueError('expected verified explain schema1')
    functions = document.get('functions')
    if not isinstance(functions, list) or not functions or len(functions) > BOUNDS['max_functions']:
        raise ValueError('missing or excessive verified functions')
    blocks, instructions, helpers = 0, 0, 0
    for function in functions:
        if not isinstance(function.get('name'), str) or not isinstance(function.get('blocks'), list):
            raise ValueError('incomplete verified function')
        helpers += function['name'].startswith('$comparison')
        blocks += len(function['blocks'])
        for block in function['blocks']:
            if not isinstance(block.get('instructions'), list):
                raise ValueError('incomplete verified block')
            instructions += len(block['instructions'])
    return dict(functions=len(functions), helpers=helpers, blocks=blocks,
                instructions=instructions, records=len(document['records']), variants=len(document['variants']))


def exact_rows(rows, sizes):
    if len(rows) != len(sizes) or [row.get('size') for row in rows] != list(sizes):
        raise ValueError('size measurements are missing, duplicated or out of order')
    return rows


def growth(rows, metric, limit):
    values = [positive(row[metric], metric) for row in rows]
    ratios = [right / left for left, right in zip(values, values[1:])]
    if any(ratio > limit for ratio in ratios):
        raise ValueError(f'{metric} growth exceeds {limit}: {ratios}')
    return ratios


def structural_checks(rows):
    repeat = exact_rows(rows['repeated'], REPEATS)
    helpers = [positive(row['metrics']['helpers'], 'helpers') for row in repeat]
    if len(set(helpers)) != 1:
        raise ValueError('repeated sites duplicated comparison helpers')
    ir = growth(repeat[1:], 'ir_bytes', BOUNDS['repeated_ir_ratio'])
    names = exact_rows(rows['nominals'], NOMINALS)
    initial = positive(names[0]['metrics']['helpers'], 'helpers')
    for row in names:
        if not 0 < row['metrics']['helpers'] <= row['size'] * initial:
            raise ValueError('distinct nominal helpers exceed linear growth')
    ratios = {'repeated_ir': ir}
    for kind in ('sort', 'unique'):
        samples = exact_rows(rows[kind], SIZES)
        ratios[kind] = growth(samples, 'instructions', BOUNDS[f'{kind}_instruction_ratio'])
    return ratios


def ordinary_comparison(baseline, candidate):
    if len(baseline) != SAMPLES or len(candidate) != SAMPLES:
        raise ValueError('ordinary comparison needs all nine paired samples')
    result = {}
    for field, allowance in [('elapsed_ns', BOUNDS['ordinary_time_ns']),
                             ('peak_rss_bytes', BOUNDS['ordinary_rss_bytes'])]:
        before = statistics.median(positive(row[field], field) for row in baseline)
        after = statistics.median(positive(row[field], field) for row in candidate)
        allowed = max(before * BOUNDS['ordinary_fraction'], allowance)
        result[field] = dict(baseline_median=before, candidate_median=after, allowed_increase=allowed)
        if after > before + allowed:
            raise ValueError(f'ordinary {field} regression: {after} > {before} + {allowed}')
    return result


def baseline_identity(pair, review_path):
    review = json.loads(review_path.read_text())
    if review.get('status') != 'approved' or review['source_commit'] != BASELINE:
        raise ValueError('baseline source differs from agreed E02 revision')
    artifacts = {}
    for name in ('rava', 'librava_runtime.a'):
        path = pair / name
        expected = review['gate']['artifacts'][name]
        actual = dict(path=str(path), sha256=sha(path), bytes=path.stat().st_size)
        if actual['sha256'] != expected['sha256'] or actual['bytes'] != expected['bytes']:
            raise ValueError(f'baseline artifact identity differs: {name}')
        artifacts[name] = actual
    return dict(commit=BASELINE, target=review['target'], review_sha256=sha(review_path), artifacts=artifacts)


def scaling_identity(path, source, compiler_hash, runtime_hash):
    record = json.loads(path.read_text())
    if record['status'] != 'passed' or record['source']['commit'] != source['commit']:
        raise ValueError('scaling receipt must pass for the candidate source')
    if record['artifacts']['rava'] != compiler_hash or record['artifacts']['librava_runtime.a'] != runtime_hash:
        raise ValueError('scaling receipt uses different compiler/runtime artifacts')
    rows = record['rows']
    if len(rows) != 2 or [row['bindings'] for row in rows] != [5000, 20000]:
        raise ValueError('scaling receipt needs both existing sizes')
    samples = record['samples']
    if type(samples) is not int or not 3 <= samples <= 10 or any(len(row['samples']) != samples for row in rows):
        raise ValueError('scaling receipt samples are incomplete')
    for row in rows:
        measured = []
        for sample in row['samples']:
            if sample['build']['status'] != 'passed' or sample['run']['status'] != 'passed':
                raise ValueError('scaling sample did not complete')
            measured.append(positive(sample['build']['elapsed_ns'], 'build time'))
            stages = sample['clang']
            if len(stages) != 2 or any(stage['exit_code'] != 0 for stage in stages):
                raise ValueError('scaling Clang evidence is incomplete')
            if stages[0]['ir']['bytes'] != row['ir_bytes']:
                raise ValueError('scaling IR measurements disagree')
        if statistics.median(measured) != row['median_build_ns']:
            raise ValueError('scaling median differs from retained samples')
    ratio = positive(rows[1]['median_build_ns'], 'large build') / positive(rows[0]['median_build_ns'], 'small build')
    if ratio != record['fourfold_build_ratio'] or ratio > BOUNDS['scaling_ratio'] or not 0 < rows[1]['ir_bytes'] <= BOUNDS['scaling_ir_bytes']:
        raise ValueError('unchanged native scaling bounds failed')
    return dict(path=str(path), sha256=sha(path), fourfold_build_ratio=ratio, ir_bytes=rows[1]['ir_bytes'])


def execute(command, root, env, path, expected=None, timeout=180):
    process, stdout, stderr = run_process(command, root, env, path, timeout=timeout, log_limit=8 * 1024 * 1024)
    if stderr or expected is not None and stdout != expected.encode():
        raise ValueError(f'unexpected process output: {path}')
    return process, stdout


def check(compiler, source, folder, env):
    process, stdout = execute([compiler, 'check', source, '--json'], ROOT, env, folder / 'check')
    if json.loads(stdout).get('success') is not True:
        raise ValueError('compiler check did not succeed')
    return process


def build(compiler, runtime, source, executable, folder, env, clang, wrapper):
    log = folder / 'clang.jsonl'
    own = dict(env, RAVA_RUNTIME_LIB=str(runtime), RAVA_CLANG=str(wrapper),
               RAVA_CONCEPT_CLANG=clang, RAVA_CONCEPT_LOG=str(log))
    process, stdout = execute([compiler, 'build', source, '-o', executable, '--json'], ROOT, own, folder / 'build', timeout=300)
    if json.loads(stdout).get('native_optimization') != '-O0':
        raise ValueError('native optimization differs from the agreed -O0')
    stages = [json.loads(line) for line in log.read_text().splitlines()]
    if len(stages) != 2 or any(row['exit_code'] != 0 for row in stages) or 'ir' not in stages[0]:
        raise ValueError('Clang compile/link evidence is incomplete')
    return dict(process=process, clang=stages, ir_bytes=positive(stages[0]['ir']['bytes'], 'IR bytes'))


def reference(compiler, source, folder, env, expected):
    process, stdout = execute([compiler, 'reference', source, '--json'], ROOT, env, folder / 'reference')
    result = json.loads(stdout)
    if result.get('success') is not True or result.get('output') != expected:
        raise ValueError('reference result differs from the independent oracle')
    stats = result['statistics']
    positive(stats['instructions'], 'instructions')
    for name in ('maximum_call_frames', 'maximum_allocation_frames',
                 'maximum_live_values', 'maximum_heap_bytes', 'maximum_live_registers'):
        if type(stats[name]) is not int or stats[name] < 0:
            raise ValueError(f'{name} must be a nonnegative integer')
    return dict(process=process, statistics=stats)


def boundary(command, folder, env):
    try:
        run_process(command, ROOT, dict(env, RAVA_MAX_STEPS='1',
                                       RAVA_DIAGNOSTICS_FORMAT='json'), folder)
    except ProcessFailure as error:
        record = error.record
        if not record or record.get('exit_code') != 70:
            raise
        stdout, stderr = [(folder / f'{stream}.log').read_bytes().strip() for stream in ('stdout', 'stderr')]
        document = json.loads(stdout or stderr)
        diagnostics = document.get('diagnostics', [document])
        if len(diagnostics) != 1:
            raise ValueError('step-boundary result needs one structured failure') from error
        explanation = diagnostics[0].get('explanation') or {}
        budgets = [fact.get('value', {}) for fact in explanation.get('facts', [])]
        if explanation.get('reason') != 'runtime.limit' or not any(
                fact.get('kind') == 'budget' and fact.get('name') == 'execution step'
                and type(fact.get('maximum')) is int and fact['maximum'] == 1
                and type(fact.get('observed')) is int and fact['observed'] > 1 for fact in budgets):
            raise ValueError('step-boundary result is not the requested one-step budget failure') from error
        return dict(process=record, diagnostics=document)
    raise ValueError('existing one-step budget was unexpectedly accepted')


def campaign(args, out, report):
    env = clean_env()
    report['source'] = source_identity(ROOT, args.source_manifest)
    report['baseline'] = baseline_identity(args.baseline_pair, args.baseline_review)
    report['artifacts'] = {name: dict(path=str(path), sha256=sha(path), bytes=path.stat().st_size)
                           for name, path in [('rava', args.compiler), ('librava_runtime.a', args.runtime)]}
    report['scaling'] = scaling_identity(args.scaling_report, report['source'],
        report['artifacts']['rava']['sha256'], report['artifacts']['librava_runtime.a']['sha256'])
    clang = shutil.which(env.get('RAVA_CLANG', 'clang'))
    if clang is None:
        raise ValueError('Clang is unavailable')
    report['tools'] = dict(clang=text_command([clang, '--version'], ROOT, env),
                           python=sys.version, platform=platform.platform(), machine=platform.machine())
    wrapper = out / 'clang-wrapper'
    wrapper.write_text('#!' + sys.executable + '\n' + WRAPPER)
    wrapper.chmod(0o755)
    rows = report['rows'] = {name: [] for name in ('repeated', 'nominals', 'sort', 'unique')}
    for kind, sizes, generate in [('repeated', REPEATS, repeated), ('nominals', NOMINALS, nominal),
                                  ('sort', SIZES, lambda size: collection('sort', size)),
                                  ('unique', SIZES, lambda size: collection('unique', size))]:
        for size in sizes:
            folder = out / f'{kind}-{size}'; folder.mkdir()
            text, expected = generate(size)
            source = folder / 'input.rava'; source.write_text(text)
            row = dict(size=size, source_sha256=sha(source), source_bytes=source.stat().st_size,
                       expected_sha256=digest(expected.encode()))
            rows[kind].append(row)
            save(out / 'report.json', report)
            row['check'] = check(args.compiler, source, folder, env)
            row['explain'], explain = execute([args.compiler, 'explain', source, '--json'], ROOT, env, folder / 'explain')
            row['metrics'] = metrics(json.loads(explain))
            row['reference'] = reference(args.compiler, source, folder, env, expected)
            row['instructions'] = row['reference']['statistics']['instructions']
            executable = folder / 'native'
            try:
                row['build'] = build(args.compiler, args.runtime, source, executable, folder, env, clang, wrapper)
                row['ir_bytes'] = row['build']['ir_bytes']
                row['native'], _ = execute([executable], ROOT, env, folder / 'native-run', expected)
                if kind in ('sort', 'unique') and size == SIZES[-1]:
                    row['boundaries'] = dict(reference=boundary([args.compiler, 'reference', source, '--json'], folder / 'reference-limit', env),
                                             native=boundary([executable], folder / 'native-limit', env))
            finally:
                executable.unlink(missing_ok=True)
            save(out / 'report.json', report)
    report['growth'] = structural_checks(rows)
    report['ordinary'] = []
    for name, expected in [('answer', '42\n'), ('tail-sum', '5000050000\n'), ('record-counter', '50005000\n')]:
        folder = out / name; folder.mkdir()
        source = ROOT / 'examples/native' / f'{name}.rava'
        row = dict(name=name, source_sha256=sha(source), variants={})
        report['ordinary'].append(row)
        binaries = {}
        try:
            for variant, compiler, runtime in [('baseline', args.baseline_pair / 'rava', args.baseline_pair / 'librava_runtime.a'),
                                               ('candidate', args.compiler, args.runtime)]:
                part = folder / variant; part.mkdir()
                own = row['variants'][variant] = dict(samples=[])
                own['check'] = check(compiler, source, part, env)
                own['explain'], explain = execute([compiler, 'explain', source, '--json'], ROOT, env, part / 'explain')
                own['metrics'] = metrics(json.loads(explain))
                if own['metrics']['helpers']:
                    raise ValueError('ordinary control unexpectedly generated comparison helpers')
                own['reference'] = reference(compiler, source, part, env, expected)
                executable = part / 'native'; binaries[variant] = executable
                own['build'] = build(compiler, runtime, source, executable, part, env, clang, wrapper)
                for index in range(WARMUPS):
                    execute([executable], ROOT, env, part / f'warm-{index}', expected)
            for index in range(SAMPLES):
                for variant in (('baseline', 'candidate') if index % 2 == 0 else ('candidate', 'baseline')):
                    process, _ = execute([binaries[variant]], ROOT, env, folder / variant / f'sample-{index}', expected)
                    row['variants'][variant]['samples'].append(process)
                save(out / 'report.json', report)
            row['comparison'] = ordinary_comparison(row['variants']['baseline']['samples'], row['variants']['candidate']['samples'])
        finally:
            for path in binaries.values():
                path.unlink(missing_ok=True)
    if source_identity(ROOT, args.source_manifest) != report['source']:
        raise ValueError('candidate source changed during qualification')
    if baseline_identity(args.baseline_pair, args.baseline_review) != report['baseline']:
        raise ValueError('baseline identity changed during qualification')
    for artifact in report['artifacts'].values():
        if sha(artifact['path']) != artifact['sha256']:
            raise ValueError('candidate artifact changed during qualification')
    if sha(args.scaling_report) != report['scaling']['sha256']:
        raise ValueError('scaling receipt changed during qualification')


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--compiler', type=Path, required=True)
    parser.add_argument('--runtime', type=Path, required=True)
    parser.add_argument('--candidate-profile', choices=('dev', 'release'), required=True)
    parser.add_argument('--baseline-pair', type=Path, required=True)
    parser.add_argument('--baseline-profile', choices=('dev', 'release'), required=True)
    parser.add_argument('--baseline-review', type=Path, required=True)
    parser.add_argument('--source-manifest', type=Path)
    parser.add_argument('--scaling-report', type=Path, required=True)
    args = parser.parse_args(argv)
    for name in ('output', 'compiler', 'runtime', 'baseline_pair', 'baseline_review', 'scaling_report'):
        setattr(args, name, getattr(args, name).resolve())
    if args.source_manifest:
        args.source_manifest = args.source_manifest.resolve()
    out = args.output; out.mkdir(parents=True, exist_ok=False)
    report = dict(schema_version=1, status='running', bounds=BOUNDS, warmups=WARMUPS, samples=SAMPLES,
                  profiles=dict(baseline=args.baseline_profile, candidate=args.candidate_profile, native='-O0'))
    try:
        campaign(args, out, report)
        report['status'] = 'passed'
    except (Exception, KeyboardInterrupt) as error:
        report.update(status='failed', error=str(error) or type(error).__name__, failed_process=getattr(error, 'record', None))
    finally:
        save(out / 'report.json', report)
    print(json.dumps(dict(status=report['status'], report=str(out / 'report.json'))), flush=True)
    return 0 if report['status'] == 'passed' else 1


if __name__ == '__main__':
    raise SystemExit(main())
