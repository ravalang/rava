#!/usr/bin/env python3
"""Bind the P03 test inventory to two retained full-gate receipts; run no children."""
import sys
sys.dont_write_bytecode = True
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re

os.environ['PYTHONDONTWRITEBYTECODE'] = '1'
ANSI = re.compile(r'\x1b\[[0-?]*[ -/]*[@-~]')
HEADER = re.compile(r'^\s*Running (.+) \(([^()]+)\)\s*$')
SUMMARY = re.compile(r'^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured; (\d+) filtered out;')
TEST = re.compile(r'^test ([A-Za-z0-9_:]+) \.\.\. (ok|FAILED|ignored)(?:\b.*)?$')
PLATFORMS = {'macos': ('aarch64-apple-darwin', {'arm64', 'aarch64'}),
             'linux': ('aarch64-unknown-linux-gnu', {'aarch64', 'arm64'})}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def sha(path):
    digest = hashlib.sha256()
    with Path(path).open('rb') as source:
        while block := source.read(1024 * 1024):
            digest.update(block)
    return digest.hexdigest()


def read_bound(path, bindings):
    path = Path(path).resolve(strict=True)
    require(path.is_file(), 'input is not a regular file: ' + str(path))
    data = path.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    previous = bindings.setdefault(str(path), digest)
    require(previous == digest, 'input changed while reading: ' + str(path))
    return data, {'path': str(path), 'sha256': digest}


def parse_blocks(text):
    blocks = []
    current = None
    for number, line in enumerate(ANSI.sub('', text).splitlines(), 1):
        if match := HEADER.fullmatch(line):
            current = {'source': match[1], 'binary': match[2], 'header_line': number,
                       'tests': [], 'summary': None}
            blocks.append(current)
        elif current is not None:
            if match := TEST.fullmatch(line):
                current['tests'].append({'name': match[1], 'outcome': match[2], 'line': number})
            elif match := SUMMARY.match(line):
                require(current['summary'] is None, 'duplicate libtest summary')
                current['summary'] = {'outcome': match[1], 'passed': int(match[2]),
                                      'failed': int(match[3]), 'ignored': int(match[4]),
                                      'line': number}
                current = None
    return blocks


def bind_test(blocks, item):
    expected_source = ('unittests src/lib.rs' if item['target_kind'] == 'lib'
                       else 'tests/' + item['target_name'] + '.rs')
    binary_pattern = re.compile(re.escape(item['target_name']) + r'-[0-9a-f]+')
    hits = [(block, event) for block in blocks
            if block['source'] == expected_source
            and binary_pattern.fullmatch(Path(block['binary']).name)
            for event in block['tests'] if event['name'] == item['test_name']]
    require(len(hits) == 1, item['id'] + ': exact target/test event count is ' + str(len(hits)))
    block, event = hits[0]
    require(event['outcome'] == 'ok', item['id'] + ': test did not pass')
    summary = block['summary']
    require(summary is not None and summary['outcome'] == 'ok' and summary['failed'] == 0,
            item['id'] + ': containing target did not complete successfully')
    require(summary['passed'] > 0, item['id'] + ': containing target has no passed tests')
    return {'id': item['id'], 'package': item['package'], 'target': item['target_name'],
            'test_name': item['test_name'], 'binary': block['binary'],
            'header_line': block['header_line'], 'test_line': event['line'], 'summary': summary}


def load_join(path, bindings):
    data, identity = read_bound(path, bindings)
    join = json.loads(data)
    require(re.fullmatch(r'[0-9a-f]{40}', join.get('source_commit') or '') is not None,
            'join awaits the final source commit')
    manifest_ref = join['full_source_manifest']
    data, manifest_identity = read_bound(manifest_ref['path'], bindings)
    require(manifest_identity['sha256'] == manifest_ref['sha256'], 'join manifest hash differs')
    manifest = json.loads(data)
    require(manifest['commit'] == join['source_commit'], 'join source commit differs from manifest')
    require(len(manifest['files']) == manifest_ref['files'], 'join source count differs')
    tests = join['test_inventory']
    require(tests and len({item['id'] for item in tests}) == len(tests), 'test inventory IDs are invalid')
    for item in tests:
        require(manifest['files'].get(item['source_path']) == item['source_sha256'],
                item['id'] + ': test source differs from final manifest')
        require(item['target_kind'] in ('lib', 'test'), item['id'] + ': unsupported target kind')
        require(item['target_kind'] != 'lib' or item['target_name'] == item['package'].replace('-', '_'),
                item['id'] + ': library target/package differs')
        source_path = PurePosixPath(item['source_path'])
        require(not source_path.is_absolute() and str(source_path) == item['source_path']
                and '..' not in source_path.parts,
                item['id'] + ': test source path is not normalized relative POSIX text')
        require(item['target_kind'] != 'lib' or item['source_path'].startswith(
                'crates/' + item['package'] + '/src/'),
                item['id'] + ': library source/package differs')
        require(item['target_kind'] != 'test' or item['source_path'] ==
                'crates/' + item['package'] + '/tests/' + item['target_name'] + '.rs',
                item['id'] + ': integration target/package source differs')
        require(item['gate_log_line'] == 'test ' + item['test_name'] + ' ... ok',
                item['id'] + ': selector differs from exact test name')
    return join, identity, manifest_identity


def gate_command_passes(run):
    """The single xtask run, or the incremental gate (Design 107) with every stage run or reused."""
    command = run.get('command') or []
    if command == ['cargo', 'xtask', 'verify']:
        return True
    if len(command) >= 3 and command[1:3] == ['-B', 'tools/gate.py']:
        stages = run.get('stages') or {}
        rows = stages.get('stages') or []
        return (stages.get('status') == 'passed' and bool(rows)
                and all(row.get('status') in ('ran', 'reused') for row in rows))
    return False


def bind_gate(path, platform, join, bindings, observation):
    data, observation['receipt'] = read_bound(path, bindings)
    run = json.loads(data)
    observation['retained_status'] = run.get('status')
    parent = Path(observation['receipt']['path']).parent
    log_data, observation['verify_log'] = read_bound(parent / 'verify.log', bindings)
    records = run['records']
    require(records.get('verify.log') == observation['verify_log']['sha256'], 'verify.log hash differs')
    require(run.get('status') == 'passed' and run.get('exit_code') == 0
            and run.get('interrupted') is False, 'full gate is failed, interrupted or incomplete')
    require(not any(run.get(key) for key in ('error', 'source_error', 'e02_process_log_error')),
            'full gate retains a closure error')
    manifest_ref = join['full_source_manifest']
    require(run.get('source_commit') == join['source_commit'], 'gate source commit differs')
    require(run.get('source_manifest_sha256') == manifest_ref['sha256'], 'gate manifest hash differs')
    require(all(run.get(key) == manifest_ref['files'] for key in
                ('source_files_before', 'source_files_after', 'source_files_final')),
            'complete before/after/final source closure differs')
    require(gate_command_passes(run), 'full gate command differs or its stages did not all pass')
    target, machines = PLATFORMS[platform]
    require(run.get('target') == target and run.get('machine') in machines, 'supported platform differs')
    source_data, source_identity = read_bound(parent / 'source.json', bindings)
    require(source_identity['sha256'] == manifest_ref['sha256'] == records.get('source.json'),
            'copied gate source manifest differs')
    require(json.loads(source_data)['commit'] == join['source_commit'], 'copied source commit differs')
    for relative, expected in records.items():
        relative = Path(relative)
        require(not relative.is_absolute() and '..' not in relative.parts, 'invalid retained record path')
        record_path = (parent / relative).resolve(strict=True)
        require(parent in record_path.parents, 'retained record escapes gate directory')
        require(record_path.is_file() and sha(record_path) == expected, 'retained record differs: ' + str(relative))
        bindings[str(record_path)] = expected
    blocks = parse_blocks(log_data.decode('utf-8', errors='strict'))
    observation.update(status='gate-tests-bound', target=target,
                       tests=[bind_test(blocks, item) for item in join['test_inventory']])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for field in ('join', 'macos-run', 'linux-run', 'output'):
        parser.add_argument('--' + field, required=True, type=Path)
    args = parser.parse_args()
    bindings = {str(Path(__file__).resolve()): sha(__file__)}
    result = {'schema': 'rava.p03-exact-gate-log-bindings', 'version': 1, 'status': 'failed',
              'scope': 'Final source and exact tests in full gates; campaign, release and coordinator joins remain separate.',
              'platforms': {}, 'errors': []}
    try:
        join, result['join'], result['manifest'] = load_join(args.join, bindings)
        result['source_commit'] = join['source_commit']
        for platform, path in [('macos', args.macos_run), ('linux', args.linux_run)]:
            observation = result['platforms'][platform] = {'status': 'refused', 'requested_receipt': str(path)}
            try:
                bind_gate(path, platform, join, bindings, observation)
            except Exception as error:
                observation['error'] = type(error).__name__ + ': ' + str(error)
                result['errors'].append(platform + ': ' + observation['error'])
    except Exception as error:
        result['errors'].append(type(error).__name__ + ': ' + str(error))
    for path, expected in bindings.items():
        try:
            require(sha(path) == expected, 'input changed before binding closure: ' + path)
        except Exception as error:
            result['errors'].append(str(error))
    result['bound_inputs'] = bindings
    if not result['errors'] and len(result['platforms']) == 2:
        result['status'] = 'both-full-gate-test-joins-bound'
    with args.output.open('x') as destination:
        json.dump(result, destination, indent=2)
        destination.write('\n')
    return 0 if result['status'] == 'both-full-gate-test-joins-bound' else 1


if __name__ == '__main__':
    raise SystemExit(main())
