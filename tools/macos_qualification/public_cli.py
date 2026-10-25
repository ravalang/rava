#!/usr/bin/env python3
"""Retain public P03 execution with the reviewed platform host selection."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys


def require(condition, message):
    if not condition:
        raise ValueError(message)


def sha(path):
    value = hashlib.sha256()
    with Path(path).open('rb') as source:
        while block := source.read(65536):
            value.update(block)
    return value.hexdigest()


class Campaign:
    def __init__(self, args):
        self.args = args
        self.root = Path(args.output).resolve()
        self.root.mkdir()
        self.env = {key: value for key, value in os.environ.items()
                    if not key.startswith('RAVA_')}
        self.env['RAVA_STANDARD_LIBRARY'] = str(Path(args.standard).resolve())
        self.rows = []
        self.checks = []
        self.records = {'schema': 'rava.p03-public-cli', 'version': 1,
                        'status': 'running', 'source_commit': args.commit,
                        'compiler': {'path': str(Path(args.rava).resolve()), 'sha256': sha(args.rava)},
                        'host_selection': {'path': str(Path(args.toolchain).resolve()),
                                           'sha256': sha(args.toolchain)},
                        'script_sha256': sha(__file__), 'commands': self.rows, 'checks': self.checks}

    def put(self, project, path, text):
        target = project / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(text.encode())

    def project(self, name, source, *, children='', grants='', standard=''):
        root = self.root / name
        root.mkdir()
        self.put(root, 'rava.toml', self.manifest(name, 'App', 'app.rava',
                 children=children, grants=grants, standard=standard))
        self.put(root, 'app.rava', source)
        return root

    @staticmethod
    def manifest(name, domain, source, *, package=False, children='', grants='', standard=''):
        return (f"[project]\nname='{name}'\nlanguage='0.0.1'\nunicode='16.0.0'\n"
                "markdown='commonmark-0.31.2-safe'\n"
                + (f"[package]\nname='{name}'\nversion='1.0.0'\nexports=['{domain}']\n" if package else '')
                + f"[grants]\n{grants}[modules]\n{domain}='{source}'\n{children}{standard}")

    def invoke(self, project, verb, *extra, code=0, output=None):
        name = f'{len(self.rows):03}-{project.name}-{verb}'
        command = [self.args.rava, verb, '--manifest', str(project / 'rava.toml'),
                   '--toolchain', self.args.toolchain, *extra]
        try:
            record, stdout, stderr = run_process(command, project, self.env,
                                                self.root / name, timeout=1800)
        except ProcessFailure as error:
            record = error.record
            stdout = (self.root / name / 'stdout.log').read_bytes()
            stderr = (self.root / name / 'stderr.log').read_bytes()
        self.rows.append(record)
        if record.get('exit_code') != code or (record.get('error') and not str(record['error']).startswith('process exited ')):
            raise ValueError(f'{name}: {record}; stderr={stderr[-3000:]!r}')
        if output is not None and stdout != output.encode():
            raise ValueError(f'{name}: expected {output!r}; got {stdout!r}')
        record['expected_exit'] = code
        record['qualification_status'] = 'passed'
        return stdout, stderr

    def pair(self, project, expected, *runtime):
        self.invoke(project, 'lock')
        lock = (project / 'rava.lock').read_bytes()
        self.invoke(project, 'check')
        self.invoke(project, 'reference', *runtime, output=expected)
        self.invoke(project, 'run', *runtime, output=expected)
        if (project / 'rava.lock').read_bytes() != lock:
            raise ValueError('execution changed the retained lock')
        self.checks.append({'case': project.name, 'engines': ['reference', 'native'], 'status': 'passed'})

    def run(self):
        dependency = "[dependencies.Lib]\npath='lib/rava.toml'\n"
        source = ("domain App\nimport Lib.Library as L\n## @rava 1\n## café 🌱\n"
                  "## @example documented-failure test\n## ```rava\n## domain Example\n"
                  "## def main() ret Bool =\n##   return false\n## ```\n"
                  "public def answer() ret Int =\n  return call L.answer()\n"
                  "def main() ret Int =\n  return call answer()\n"
                  "## @rava 1\n## @test\ndef succeeds() ret Bool =\n  return call answer() is 42\n"
                  "## @rava 1\n## @test\ndef fails() ret Bool =\n  return false\n").replace('\n', '\r\n')
        app = self.project('local-tests', source, children=dependency)
        self.put(app, 'lib/rava.toml', self.manifest('library', 'Library', 'library.rava', package=True))
        self.put(app, 'lib/library.rava', 'domain Library\r\npublic def answer() ret Int =\r\n  return 42\r\n')
        self.pair(app, '42\n')
        listed = json.loads(self.invoke(app, 'test', '--list', '--json')[0])
        require(listed['identity_profile'] == 'resolved-v2' and len(listed['discovered']) == 2,
                'test discovery must retain the resolved identity and both declarations')
        original_lock = (app / 'rava.lock').read_bytes()
        for flags in [('--reference',), ()]:
            engine = 'reference' if flags else 'native'
            passed = json.loads(self.invoke(app, 'test', *flags, '--entry', 'App.succeeds', '--json')[0])
            require(passed['status'] == 'passed' and passed['receipts'][0]['settlement'] == 'completed',
                    f'{engine}: the passing test must complete')
            failed = json.loads(self.invoke(app, 'test', *flags, '--entry', 'App.fails', '--json', code=1)[0])
            require(failed['receipts'][0]['assertion'] == 'failed',
                    f'{engine}: the false assertion must fail')
            labels = failed['receipts'][0]['diagnostics'][0]['labels']
            require(any(row['source'].endswith('/app.rava') and row['line'] == 21 for row in labels),
                    f'{engine}: the assertion must retain its original source location')
            docs = json.loads(self.invoke(app, 'test', *flags, '--doc', '--json', code=1)[0])
            require(docs['receipts'][0]['status'] == 'failed',
                    f'{engine}: the false documentation assertion must fail')
            labels = docs['receipts'][0]['diagnostics'][0]['labels']
            require(any(row['source'].endswith('/app.rava') and 5 <= row['line'] <= 10 for row in labels),
                    f'{engine}: the example must retain its authored source location')
            self.checks.append({'case': 'tests-and-documentation-originals', 'engine': engine, 'status': 'passed'})
        require((app / 'rava.lock').read_bytes() == original_lock,
                'test and documentation execution changed the retained lock')

        task = self.project('task-import',
            'domain App\nimport Lib.Library as L\n'
            'def main(using workers of TaskAuthority) ret Bool requires [FileRead, FileWrite, Network, Clock, Random, Console, State, Task] =\n'
            '  let first be function() ret Outcome of Int because String =\n'
            '    return perfect with call L.answer()\n'
            '  return when call run tasks(in: [first, first], maximum: 2, using: workers)\n'
            '    is perfect with values then\n'
            '      yield values is [perfect with 42, perfect with 42]\n'
            '    is imperfect with issue then\n'
            '      yield false\n', children=dependency,
            grants="[grants.workers]\nkind='task'\nmaximum_tasks=4\n")
        self.put(task, 'lib/rava.toml', self.manifest('library', 'Library', 'library.rava', package=True))
        self.put(task, 'lib/library.rava', 'domain Library\npublic def answer() ret Int =\n  return 42\n')
        self.pair(task, 'true\n', '--grant', 'using=workers')

        diamond = self.project('diamond-owner',
            'domain App\nimport Left.Bridge as Left\nimport Right.Bridge as Right\n'
            'def main() ret Int =\n  return call Right.read(value: call Left.make())\n',
            children="[dependencies.Left]\npath='left/rava.toml'\n[dependencies.Right]\npath='right/rava.toml'\n")
        for side in ['left', 'right']:
            self.put(diamond, f'{side}/rava.toml', self.manifest(side, 'Bridge', 'bridge.rava', package=True, children=dependency))
            self.put(diamond, f'{side}/lib/rava.toml', self.manifest('shared', 'Library', 'library.rava', package=True))
            self.put(diamond, f'{side}/lib/library.rava', 'domain Library\npublic type Box has\n  value of Int\n')
        self.put(diamond, 'left/bridge.rava', 'domain Bridge\nimport Lib.Library as L\npublic def make() ret L.Box =\n  return L.Box {value: 42}\n')
        self.put(diamond, 'right/bridge.rava', 'domain Bridge\nimport Lib.Library as L\npublic def read(value of L.Box) ret Int =\n  return value.value\n')
        self.pair(diamond, '42\n')

        standard = self.project('standard-child-only',
            'domain App\nimport Lib.Library as L\ndef main() ret Bool =\n  return call L.answer() is "RAVA"\n',
            children=dependency)
        self.put(standard, 'lib/rava.toml', self.manifest('standard-library', 'Library', 'library.rava',
                 package=True, standard="[standard]\nmodules=['Rava.String']\n"))
        self.put(standard, 'lib/library.rava',
            'domain Library\nimport Rava.String as Strings\npublic def answer() ret String =\n'
            '  return call Strings.uppercase string(from: "rava")\n')
        self.pair(standard, 'true\n')
        closed_source = (
            'domain App\nimport Lib.Library as L\nimport Own as Own\ndef main() ret Bool =\n'
            '  let first be call L.make(code: 42, note: "first")\n'
            '  let second be call L.make(code: 42, note: "second")\n'
            '  let third be call L.make(code: 43, note: "first")\n'
            '  return call Own.compare(first: first, second: second, third: third)\n')
        closed = self.project('closed-sibling-library', closed_source,
            children="Own='own.rava'\n[dependencies.Lib]\npath='../closed-model-library/rava.toml'\n")
        self.put(closed, 'own.rava',
            'domain Own\nimport Lib.Library as L\n'
            'public def compare(first of L.Envelope, second of L.Envelope, third of L.Envelope) ret Bool =\n'
            '  return first.token is second.token and first.token is not third.token and call L.stamp(from: first) is 7\n')
        self.put(self.root, 'closed-model-library/rava.toml',
            self.manifest('closed-model', 'Library', 'library.rava', package=True))
        self.put(self.root, 'closed-model-library/library.rava',
            'domain Library\ntype HiddenKey has\n  ordinal of Int\n'
            'public closed type Token has\n  code of Int\n  and note of String\n  supports equality using function key\n'
            'def key(from token of Token) ret HiddenKey =\n  return HiddenKey {ordinal: token.code}\n'
            'public type Envelope has\n  token of Token\n  and private stamp of Int\n'
            'public def make(code of Int, note of String) ret Envelope =\n'
            '  return Envelope {token: Token {code: code, note: note}, stamp: 7}\n'
            'public def stamp(from envelope of Envelope) ret Int =\n  return envelope.stamp\n')
        self.pair(closed, 'true\n')
        previous_lock = (closed / 'rava.lock').read_bytes()
        for name, result, expression in [
            ('ordinary-private-field', 'Int', 'envelope.stamp'),
            ('closed-field', 'Int', 'envelope.token.code'),
            ('closed-constructor', 'L.Token', 'L.Token {code: 42, note: "forged"}'),
        ]:
            self.put(closed, 'app.rava',
                f'domain App\nimport Lib.Library as L\ndef main() ret {result} =\n'
                '  let envelope be call L.make(code: 42, note: "first")\n'
                f'  return {expression}\n')
            # A refused lock writes its JSON diagnostics to stderr.
            out, err = self.invoke(closed, 'lock', '--json', code=1)
            rejected = json.loads(out or err)
            require(any(row.get('code') == 'E_PRIVATE' for row in rejected.get('diagnostics', [])),
                    f'{name}: the sibling dependency must retain its access boundary')
            require((closed / 'rava.lock').read_bytes() == previous_lock,
                    f'{name}: rejection must retain the previous lock')
            self.checks.append({'case': 'sibling-' + name + '-refusal', 'status': 'passed'})
        self.put(closed, 'app.rava', closed_source)

        aliases = self.project('alias-initialization',
            'domain App\nimport Left.Library as Left\nimport Right.Library as Right\n'
            'let total be call Left.answer() plus call Right.answer()\n'
            'def main() ret Int =\n  return total\n',
            children="[dependencies.Left]\npath='lib/rava.toml'\n[dependencies.Right]\npath='lib/rava.toml'\n")
        self.put(aliases, 'lib/rava.toml',
            self.manifest('constant-library', 'Library', 'library.rava', package=True))
        self.put(aliases, 'lib/library.rava',
            'domain Library\nlet base be 40\nlet amount be base plus 2\n'
            'public def answer() ret Int =\n  return amount\n')
        self.pair(aliases, '84\n')
        self.records['status'] = 'passed'

    def save(self):
        self.records['case_count'] = len(self.checks)
        self.records['command_count'] = len(self.rows)
        self.records['artifacts'] = {str(path.relative_to(self.root)): sha(path)
                                    for path in self.root.rglob('*') if path.is_file() and path.name != 'report.json'}
        (self.root / 'report.json').write_text(json.dumps(self.records, indent=2, ensure_ascii=True) + '\n')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for field in ['workspace', 'rava', 'standard', 'toolchain', 'output', 'commit']:
        parser.add_argument('--' + field, required=True)
    args = parser.parse_args()
    sys.path.insert(0, str(Path(args.workspace).resolve() / 'tools'))
    from benchmark import run_process, ProcessFailure
    campaign = Campaign(args)
    try:
        campaign.run()
    except BaseException as error:
        campaign.records.update(status='failed', error=f'{type(error).__name__}: {error}')
        raise
    finally:
        campaign.save()
