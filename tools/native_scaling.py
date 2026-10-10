#!/usr/bin/env python3
"""Repeated 5k/20k literal-binding compilation with separately timed Clang stages."""
from __future__ import annotations
import argparse
import json
import os
from pathlib import Path
import shutil
import statistics
import sys
from benchmark import clean_env, run_process, save, sha, source_identity

ROOT = Path(__file__).resolve().parent.parent
WRAPPER = '''import hashlib,json,os,pathlib,subprocess,sys,time
args=sys.argv[1:]; row={"arguments":args}
for arg in args:
    if arg.endswith("module.ll"):
        data=pathlib.Path(arg).read_bytes()
        row["ir"]={"bytes":len(data),"sha256":hashlib.sha256(data).hexdigest(),"lines":data.count(b"\\n")}
started=time.perf_counter_ns()
result=subprocess.run([os.environ["RAVA_SCALING_CLANG"],*args])
row.update(elapsed_ns=time.perf_counter_ns()-started,exit_code=result.returncode)
with open(os.environ["RAVA_SCALING_LOG"],"a") as output: output.write(json.dumps(row)+"\\n")
sys.exit(result.returncode)
'''


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--output', type=Path, required=True)
    p.add_argument('--samples', type=int, default=3)
    p.add_argument('--source-manifest', type=Path)
    a = p.parse_args()
    if not 3 <= a.samples <= 10: p.error('samples must be 3..10')
    out = a.output.resolve(); out.mkdir(parents=True, exist_ok=False)
    env = clean_env()
    compiler, runtime, worker = [ROOT / 'target/release' / name for name in ('rava', 'librava_runtime.a', 'xtask')]
    report = {'status': 'running', 'samples': a.samples, 'rows': []}
    try:
        report['source'] = source_identity(ROOT, a.source_manifest)
        report['artifacts'] = {p.name: sha(p) for p in (compiler, runtime, worker)}
        clang = shutil.which(env.get('RAVA_CLANG', 'clang'))
        if clang is None: raise ValueError('Clang is unavailable')
        wrapper = out / 'clang-wrapper'
        wrapper.write_text('#!' + sys.executable + '\n' + WRAPPER); wrapper.chmod(0o755)
        env.update(RAVA_CLANG=str(wrapper), RAVA_RUNTIME_LIB=str(runtime), RAVA_SCALING_CLANG=clang)
        for bindings in (5000, 20000):
            folder = out / str(bindings); folder.mkdir()
            source = folder / 'input.rava'
            source.write_text('def main() ret Int =\n' + ''.join(f'  let v{i} be {i}\n' for i in range(bindings))
                              + f'  return v{bindings-1}\n')
            row = {'bindings': bindings, 'source_sha256': sha(source), 'source_bytes': source.stat().st_size, 'samples': []}
            report['rows'].append(row)
            _, reference, error = run_process([compiler, 'reference', source], ROOT, env, folder / 'reference', timeout=180)
            if reference != f'{bindings-1}\n'.encode() or error: raise ValueError('reference result mismatch')
            for index in range(a.samples):
                sample = {}
                for phase in ('check', 'emit'):
                    record, stdout, error = run_process([worker, 'bench-worker', phase, source, '1'], ROOT, env,
                        folder / f'{index}-{phase}', timeout=180)
                    if error: raise ValueError('compiler phase produced stderr')
                    sample[phase] = {**record, 'phase_ns': json.loads(stdout)['elapsed_ns']}
                clang_log = folder / f'{index}-clang.jsonl'
                env['RAVA_SCALING_LOG'] = str(clang_log)
                executable = folder / f'native-{index}'
                build, stdout, error = run_process([compiler, 'build', source, '-o', executable, '--json'], ROOT, env,
                    folder / f'{index}-build', timeout=300)
                if error or json.loads(stdout).get('native_optimization') != '-O0':
                    raise ValueError('native build changed optimization or emitted diagnostics')
                run, stdout, error = run_process([executable], ROOT, env, folder / f'{index}-run', timeout=60)
                if stdout != reference or error: raise ValueError('native/reference disagreement')
                executable.unlink()
                stages = [json.loads(line) for line in clang_log.read_text().splitlines()]
                if len(stages) != 2 or not all(s['exit_code'] == 0 for s in stages):
                    raise ValueError('expected separately observed Clang compile and link stages')
                sample.update(build=build, run=run, clang=stages)
                row['samples'].append(sample)
                save(out / 'report.json', report)
            row['median_build_ns'] = statistics.median(s['build']['elapsed_ns'] for s in row['samples'])
            row['median_clang_ns'] = statistics.median(s['clang'][0]['elapsed_ns'] for s in row['samples'])
            row['ir_bytes'] = row['samples'][0]['clang'][0]['ir']['bytes']
            print(f'{bindings} bindings: {row["median_build_ns"]/1e9:.3f}s, {row["ir_bytes"]} IR bytes', flush=True)
        report['fourfold_build_ratio'] = report['rows'][1]['median_build_ns'] / report['rows'][0]['median_build_ns']
        # A coarse scaling guard tolerates ordinary host variation while detecting
        # the reviewed 20k-binding cliff. Individual timings remain in the report.
        if report['fourfold_build_ratio'] > 6 or report['rows'][1]['ir_bytes'] > 1300 * 20000:
            raise ValueError('native scaling exceeds the reviewed growth bounds')
        report['status'] = 'passed'
    except (Exception, KeyboardInterrupt) as error:
        report['status'] = 'failed'; report['error'] = str(error) or type(error).__name__
        report['failed_process'] = getattr(error, 'record', None)
    finally:
        save(out / 'report.json', report)
    return 0 if report['status'] == 'passed' else 1


if __name__ == '__main__':
    raise SystemExit(main())
