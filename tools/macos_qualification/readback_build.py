#!/usr/bin/env python3
"""Build and run the reviewed readback source against exact frozen Cargo artifacts."""
import argparse
import hashlib
import os
from pathlib import Path
import re
import stat
import sys


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('workspace', 'source-manifest', 'target-directory', 'environment',
                 'source', 'reviewed-source-sha256', 'selection', 'output'):
        parser.add_argument('--' + name, required=True)
    parser.add_argument('--temporary-directory')
    args = parser.parse_args(argv)
    workspace = Path(args.workspace).resolve(strict=True)
    target = Path(args.target_directory).absolute()
    output = Path(args.output).absolute()
    sys.path.insert(0, str(workspace / 'tools'))
    from qualify_stdlib import build_lock
    from configuration_host.bounds import Budget, CaptureError
    from configuration_host.execution_io import Directory, counters, failure, read_json, timed
    from configuration_host.execution_plan import environment, manifest
    from configuration_host.execution_platform import checked_source, file_identity, process, read_selected
    from configuration_host.inventory import FILE_FLAGS, revision
    from configuration_catalog import _json

    def require(condition, detail):
        if not condition:
            raise CaptureError(detail)

    budget = Budget()
    budget.reserve(512 * 1024)
    source_raw, source = read_json(args.source_manifest, 1024 * 1024, budget)
    manifest(source)
    checked_source(workspace, args.source_manifest, source, source_raw, budget)
    _, selected_environment = read_json(args.environment, 64 * 1024, budget)
    environment(selected_environment)
    selected_environment.update(CARGO_NET_OFFLINE='true', CARGO_BUILD_JOBS='1', CARGO_INCREMENTAL='0',
                                CARGO_TARGET_DIR=str(target), RUSTUP_TOOLCHAIN='1.96.0',
                                RUST_TEST_THREADS='1', PYTHONDONTWRITEBYTECODE='1')
    if args.temporary_directory:
        temporary = Path(args.temporary_directory).resolve(strict=True)
        require(temporary.is_dir(), 'readback temporary directory must exist')
        selected_environment['TMPDIR'] = str(temporary)
    require(re.fullmatch('[0-9a-f]{64}', args.reviewed_source_sha256) is not None,
            'supply the independently reviewed readback source digest')
    reader_source = Path(args.source).absolute()
    reader_receipt = file_identity(reader_source, budget, 64 * 1024)
    require(reader_receipt['sha256'] == args.reviewed_source_sha256, 'readback source differs from review')
    require(not output.is_relative_to(workspace) and not output.is_relative_to(target),
            'readback evidence must remain outside source and Cargo target')
    cargo = ['cargo', 'build', '--release', '--frozen', '--message-format=json',
             '-p', 'rava-host', '-p', 'rava-source', '-p', 'rava-stdlib']
    result = {'schema': 'rava.p03-catalog-readback-execution', 'version': 1, 'status': 'failed',
              'source_commit': source['commit'], 'source_manifest': file_identity(args.source_manifest, budget),
              'reader_source': {'path': str(reader_source), **reader_receipt},
              'builder_source': file_identity(__file__, budget, 64 * 1024),
              'environment': selected_environment, 'artifacts': []}
    with Directory(output, budget) as directory:
        try:
            def copy_source():
                descriptor = os.open(reader_source, FILE_FLAGS)
                try:
                    before = os.fstat(descriptor)
                    require(stat.S_ISREG(before.st_mode) and before.st_size == reader_receipt['bytes'],
                            'reviewed readback source changed before bounded copy')
                    with os.fdopen(os.dup(descriptor), 'rb') as stream:
                        raw = stream.read(reader_receipt['bytes'] + 1)
                    require(len(raw) == reader_receipt['bytes']
                            and revision(os.fstat(descriptor)) == revision(before)
                            and revision(os.stat(reader_source, follow_symlinks=False)) == revision(before),
                            'reviewed readback source changed during bounded copy')
                    budget.hash(len(raw))
                    require(hashlib.sha256(raw).hexdigest() == reader_receipt['sha256'], 'readback source changed')
                    directory.write('reader.rs', raw)
                finally:
                    os.close(descriptor)
            # Bounded original bytes, the reader buffer and write overlap.
            # The inner call drops them before this scratch owner settles.
            with budget.scratch(4096 + 2 * 64 * 1024):
                copy_source()
            directory.json('cargo-command.json', {'command': cargo, 'cwd': str(workspace),
                                                  'environment': selected_environment})
            externs = {}
            with build_lock(target):
                with timed(7230):
                    record = process(cargo, workspace, selected_environment, output / 'cargo-build', 7200, budget)
                directory.json('cargo-process.json', record)
                checked_source(workspace, args.source_manifest, source, source_raw, budget)
                def next_artifact(stream):
                    line = stream.readline(64 * 1024 + 1)
                    if not line:
                        return False, None
                    require(len(line) <= 64 * 1024, 'Cargo artifact line exceeds its bound')
                    value = _json(line)
                    if value.get('reason') != 'compiler-artifact':
                        return True, None
                    name = value.get('target', {}).get('name')
                    if name not in ('rava_host', 'rava_source', 'rava_stdlib'):
                        return True, None
                    expected = workspace / 'crates' / name.replace('_', '-') / 'src/lib.rs'
                    if (value['target'].get('src_path') != str(expected)
                            or value.get('profile', {}).get('opt_level') != '3'
                            or value['profile'].get('test') is not False):
                        return True, None
                    filenames = [Path(item) for item in value['filenames'] if item.endswith('.rlib')]
                    require(len(filenames) == 1 and filenames[0].is_relative_to(target / 'release'),
                            'Cargo selected library artifact differs from its target')
                    return True, (name, filenames[0])
                with (output / 'cargo-build/stdout.log').open('rb') as stream:
                    while True:
                        # The decoded line and original bytes drop inside the
                        # inner call before its scratch reservation settles.
                        with budget.scratch(4096 + 66 * 64 * 1024 + 128 * 1024):
                            has_line, projected = next_artifact(stream)
                        if not has_line:
                            break
                        if projected is not None:
                            name, filename = projected
                            require(name not in externs or externs[name] == filename,
                                    'Cargo returned ambiguous selected library artifacts')
                            externs[name] = filename
                require(set(externs) == {'rava_host', 'rava_source', 'rava_stdlib'},
                        'Cargo did not return all three exact selected library artifacts')
                for name, filename in sorted(externs.items()):
                    result['artifacts'].append({'crate': name, 'path': str(filename),
                                                **file_identity(filename, budget)})
                command = ['rustc', '--edition=2024', '--crate-name=p03_catalog_readback',
                           '-C', 'opt-level=2', '-C', 'overflow-checks=yes', '-C', 'debuginfo=0',
                           '-L', 'dependency=' + str(target / 'release/deps')]
                for name, filename in sorted(externs.items()):
                    command += ['--extern', name + '=' + str(filename)]
                command += [str(output / 'reader.rs'), '-o', str(output / 'p03_catalog_readback')]
                compiler_environment = {**selected_environment, 'P03_SOURCE_COMMIT': source['commit']}
                directory.json('rustc-command.json', {'command': command, 'cwd': str(workspace),
                                                      'environment': compiler_environment})
                with timed(330):
                    record = process(command, workspace, compiler_environment, output / 'rustc-build', 300, budget)
                directory.json('rustc-process.json', record)
                for row in result['artifacts']:
                    require(file_identity(row['path'], budget) == {key: row[key] for key in ('sha256', 'bytes')},
                            'selected library artifact changed around reader compilation')
            require(file_identity(reader_source, budget, 64 * 1024) == reader_receipt, 'reviewed source changed')
            require(file_identity(output / 'reader.rs', budget, 64 * 1024) == reader_receipt,
                    'retained reader source changed during compilation')
            result['binary'] = file_identity(output / 'p03_catalog_readback', budget)
            selection = Path(args.selection).absolute()
            selected_raw, selected = read_json(selection, 64 * 1024, budget)
            inputs = [selection, Path(selected['catalog_file']), Path(selected['bindings_file'])]
            observations = [(filename, file_identity(filename, budget, 1024 * 1024)) for filename in inputs]
            command = [str(output / 'p03_catalog_readback'), str(selection)]
            directory.json('readback-command.json', {'command': command, 'cwd': str(workspace),
                                                     'environment': selected_environment})
            with timed(330):
                record = process(command, workspace, selected_environment, output / 'readback', 300, budget)
            directory.json('readback-process.json', record)
            receipt = read_selected(output / 'readback/stdout.log', budget, lambda value: dict(value), 64 * 1024)
            require(receipt.get('status') == 'passed' and receipt.get('source_commit') == source['commit']
                    and receipt.get('catalog', {}).get('digest') == observations[1][1]['sha256']
                    and receipt['catalog'].get('length') == observations[1][1]['bytes'],
                    'shared reader returned a different source or catalog receipt')
            for filename, observed in observations:
                require(file_identity(filename, budget, 1024 * 1024) == observed,
                        'selection, bindings or catalog changed around readback')
            require(file_identity(output / 'p03_catalog_readback', budget) == result['binary'],
                    'compiled reader changed during readback')
            checked_source(workspace, args.source_manifest, source, source_raw, budget)
            result.update(status='passed', readback=receipt,
                          inputs=[{'path': str(filename), **observed} for filename, observed in observations])
        except BaseException as error:
            result['failure'] = failure(error)
            raise
        finally:
            result['budget'] = counters(budget)
            directory.json('result.json', result)
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
