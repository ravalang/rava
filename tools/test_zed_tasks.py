"""Exercise Rava's task commands through the shell used by Zed."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parent.parent
TASKS = json.loads((ROOT / 'editors/zed-rava/languages/rava/tasks.json').read_text())


class ZedTasksTest(unittest.TestCase):
    def test_task_shell_preserves_paths_and_selects_the_nearest_manifest(self):
        with tempfile.TemporaryDirectory(prefix='rava-zed-tasks-') as directory:
            root = Path(directory) / "space ' quote $(touch unwanted)"
            root.mkdir()
            binary = root / 'rava binary'
            binary.write_text('#!/bin/sh\nprintf \'%s\\n\' "$@"\n')
            binary.chmod(0o755)
            standalone = root / 'stand alone.rava'
            standalone.write_text('')
            package = root / 'package'
            nested = package / 'nested'
            source = nested / 'src' / 'app.rava'
            source.parent.mkdir(parents=True)
            source.write_text('')
            for parent in [package, nested]:
                (parent / 'rava.toml').write_text('')
            for task in TASKS:
                operation = task['tags'][0].removeprefix('rava-')
                for path in [standalone, source]:
                    with self.subTest(operation=operation, path=path):
                        env = dict(os.environ, **task['env'])
                        env.update(RAVA_TASK_FILE=str(path), RAVA_TASK_BINARY=str(binary))
                        result = subprocess.run(
                            [task['shell']['program'], '-c', task['command']],
                            env=env, cwd=root, capture_output=True, text=True, timeout=5,
                        )
                        self.assertEqual(result.returncode, 0, result.stderr)
                        expected = [operation, str(path)]
                        if path == source and operation != 'format':
                            expected = [operation, '--manifest', str(nested / 'rava.toml')]
                        self.assertEqual(result.stdout.splitlines(), expected)
                        self.assertFalse((root / 'unwanted').exists())


if __name__ == '__main__':
    unittest.main()
