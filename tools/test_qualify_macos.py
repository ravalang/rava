import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

import qualify_macos

sys.path.insert(0, str(Path(__file__).resolve().parent / 'macos_qualification'))
import bind_gate_logs  # noqa: E402

COUNT = 'import os, pathlib; pathlib.Path(os.environ["FAKE_COUNTER"]).open("a").write("{0}\\n")\n'
# A campaign fake marks its start; with FAKE_OVERLAP it then waits up to 10 s for the other campaign's
# mark, so it passes only when both run at once. FAKE_FAIL names a campaign that exits with an error.
CAMPAIGN = '''import os, sys, time
from pathlib import Path
marks = Path(os.environ["FAKE_COUNTER"]).parent
(marks / "{0}.started").write_text("")
if os.environ.get("FAKE_OVERLAP"):
    deadline = time.monotonic() + 10
    while not (marks / "{1}.started").exists():
        if time.monotonic() > deadline:
            sys.exit("{1} did not run at the same time")
        time.sleep(0.05)
if os.environ.get("FAKE_FAIL") == "{0}":
    sys.exit("{0} failed on purpose")
'''
FAKES = {
    'produce': COUNT.format('produce') + '''import json, sys
from pathlib import Path
out = Path(sys.argv[sys.argv.index("--output") + 1])
release = out / "macos/extracted/rava-0-aarch64-apple-darwin"
(release / "bin").mkdir(parents=True)
(release / "share/rava/stdlib").mkdir(parents=True)
(release / "bin/rava").write_text("compiler")
(out / "macos/release").mkdir(parents=True)
(out / "macos/release/rava-0.tar.gz").write_text("archive")
(out / "macos/build-environment.json").write_text("{}")
rows = [{"target": "aarch64-apple-darwin", "profile": p, "pending": str(out / p), "digest": p, "length": 1}
        for p in ("development", "release")]
(out / "execution.json").write_text(json.dumps({"status": "pending-review", "profiles": rows}))
''',
    'prepare_review': COUNT.format('prepare_review') + '''import os, sys
from pathlib import Path
args = sys.argv
Path(args[args.index("--output") + 1]).write_text("{}")
publication = Path(args[args.index("--macos-publication") + 1])
publication.mkdir()
(publication / "host-selection.json").write_text(os.environ.get("FAKE_SELECTION", "selection"))
''',
    'pending_cases': COUNT.format('pending_cases') + '''import sys
from pathlib import Path
out = Path(sys.argv[sys.argv.index("--output") + 1])
out.mkdir()
(out / "result.json").write_text('{"status": "passed"}')
''',
    'publish': COUNT.format('publish') + '''print('{"status": "published-awaiting-readback", "catalog": {"digest": "c", "length": 1}}')
''',
    'readback_build': COUNT.format('readback_build') + '''import sys
from pathlib import Path
out = Path(sys.argv[sys.argv.index("--output") + 1])
out.mkdir()
(out / "result.json").write_text('{"status": "passed"}')
''',
    'public_cli': COUNT.format('public_cli') + CAMPAIGN.format('public_cli', 'adapters') + '''import sys
from pathlib import Path
out = Path(sys.argv[sys.argv.index("--output") + 1])
out.mkdir()
(out / "report.json").write_text('{"status": "passed", "command_count": 34, "case_count": 11}')
''',
    'adapters': COUNT.format('adapters') + CAMPAIGN.format('adapters', 'public_cli') + '''import sys
from pathlib import Path
out = Path(sys.argv[sys.argv.index("--output") + 1])
out.mkdir()
(out / "result.json").write_text('{"status": "passed"}')
''',
}


class Pipeline(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.root = Path(self.directory.name)
        steps = self.root / 'steps'
        steps.mkdir()
        for name, text in FAKES.items():
            (steps / (name + '.py')).write_text(text)
        (steps / 'catalog_readback.rs').write_text('fn main() {}\n')
        self.counter = self.root / 'count'
        programs = {name: steps / (name + '.py') for name in qualify_macos.PROGRAMS}
        patches = [mock.patch.object(qualify_macos, 'PROGRAMS', programs),
                   mock.patch.object(qualify_macos, 'READER', steps / 'catalog_readback.rs'),
                   mock.patch.dict(os.environ, {'RAVA_MACOS_STEPS': str(steps), 'FAKE_COUNTER': str(self.counter),
                                                'RAVA_GATE_STORE': str(self.root / 'store')})]
        for patch in patches:
            patch.start()
            self.addCleanup(patch.stop)

    def tearDown(self):
        self.directory.cleanup()

    def pipeline(self, **options):
        instance = qualify_macos.Pipeline({'macos': {'native': {'tool': '/', 'sysroot': '/', 'resource': '/absent',
                                                                 'entries': {}}}},
                                          self.root / 'out', 'coordinator', 'reviewer', env=dict(os.environ), **options)
        instance.out.mkdir(exist_ok=True)
        instance.files = {'tools/macos_qualification/produce.py': 'p'}
        instance.manifest = self.root / 'out/source.json'
        instance.manifest.write_text('{}')
        instance.plan = {'macos': {'native': {'tool': '/', 'sysroot': '/', 'resource': '/absent', 'entries': {}}}}
        instance.plan_path = self.root / 'out/plan.json'
        instance.plan_path.write_text('{}')
        instance.target = self.root / 'target'
        instance.environment = {'fixed': True}
        return instance

    def statuses(self, instance):
        return [step['status'] for step in instance.steps]

    def test_a_second_run_reuses_every_step_after_the_gate(self):
        first = self.pipeline()
        first.after_gate(self.root / 'gate-run.json')
        second = self.pipeline()
        second.after_gate(self.root / 'gate-run.json')
        self.assertEqual(self.statuses(first), ['ran'] * 5)
        self.assertEqual(self.statuses(second), ['reused'] * 5)
        runs = self.counter.read_text().split()
        self.assertEqual(runs[:5], ['produce', 'prepare_review', 'pending_cases', 'publish', 'readback_build'])
        self.assertEqual(sorted(runs[5:]), ['adapters', 'public_cli'])
        self.assertEqual([s['folder'] for s in first.steps], [s['folder'] for s in second.steps])

    def test_the_two_campaigns_run_at_the_same_time(self):
        with mock.patch.dict(os.environ, {'FAKE_OVERLAP': '1'}):
            instance = self.pipeline()
            instance.after_gate(self.root / 'gate-run.json')
        self.assertEqual(self.statuses(instance), ['ran'] * 5)
        self.assertEqual([step['name'] for step in instance.steps][3:], ['public-cli', 'adapters'])
        self.assertTrue(all(isinstance(step['seconds'], float) for step in instance.steps))

    def test_a_failed_campaign_lets_the_other_finish_and_be_stored(self):
        with mock.patch.dict(os.environ, {'FAKE_FAIL': 'adapters'}):
            failing = self.pipeline()
            with self.assertRaisesRegex(SystemExit, 'adapters'):
                failing.after_gate(self.root / 'gate-run.json')
        self.assertEqual(self.statuses(failing), ['ran', 'ran', 'ran', 'ran', 'failed'])
        again = self.pipeline()
        again.after_gate(self.root / 'gate-run.json')
        self.assertEqual(self.statuses(again), ['reused', 'reused', 'reused', 'reused', 'ran'])

    def test_a_native_attempt_is_reused_only_for_its_own_commit(self):
        first = self.pipeline()
        first.commit = 'a' * 40
        first.after_gate(self.root / 'gate-run.json')
        second = self.pipeline()
        second.commit = 'b' * 40
        second.after_gate(self.root / 'gate-run.json')
        self.assertEqual(self.statuses(second)[0], 'ran')
        self.assertNotEqual(first.steps[0]['folder'], second.steps[0]['folder'])

    def test_a_changed_host_selection_reruns_only_its_readers(self):
        first = self.pipeline()
        first.after_gate(self.root / 'gate-run.json')
        review = Path(first.steps[1]['folder'])
        (review / 'publication/host-selection.json').write_text('changed selection')
        second = self.pipeline()
        second.after_gate(self.root / 'gate-run.json')
        self.assertEqual(self.statuses(second), ['reused', 'reused', 'ran', 'ran', 'ran'])

    def test_full_reruns_every_step(self):
        self.pipeline().after_gate(self.root / 'gate-run.json')
        again = self.pipeline(full=True)
        again.after_gate(self.root / 'gate-run.json')
        self.assertEqual(self.statuses(again), ['ran'] * 5)

    def test_one_identity_holds_both_roles_and_a_missing_one_is_refused(self):
        qualify_macos.Pipeline({}, self.root / 'out', 'ravalang', 'ravalang')
        with self.assertRaises(SystemExit):
            qualify_macos.Pipeline({}, self.root / 'out', '', 'reviewer')

    def test_qualification_record_names_each_step(self):
        instance = self.pipeline()
        instance.after_gate(self.root / 'gate-run.json')
        instance.write('passed')
        value = json.loads((self.root / 'out/QUALIFICATION.json').read_text())
        self.assertEqual([step['name'] for step in value['steps']],
                         ['native', 'review', 'readback', 'public-cli', 'adapters'])
        self.assertTrue(all(step['receipt']['sha256'] and step['status'] == 'ran' for step in value['steps']))


class GateCommand(unittest.TestCase):
    def test_the_incremental_gate_passes_only_with_every_stage_run_or_reused(self):
        command = ['/usr/bin/python3', '-B', 'tools/gate.py', '--summary', 'gate-stages.json']
        passed = {'command': command, 'stages': {'status': 'passed', 'stages': [{'status': 'ran'}, {'status': 'reused'}]}}
        self.assertTrue(bind_gate_logs.gate_command_passes(passed))
        self.assertTrue(bind_gate_logs.gate_command_passes({'command': ['cargo', 'xtask', 'verify']}))
        failed = {'command': command, 'stages': {'status': 'failed', 'stages': [{'status': 'failed'}]}}
        self.assertFalse(bind_gate_logs.gate_command_passes(failed))
        self.assertFalse(bind_gate_logs.gate_command_passes({'command': ['make']}))


if __name__ == '__main__':
    unittest.main()
