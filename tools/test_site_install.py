"""Tests of the site's installer (Design 134, decision 9) against a local server and a stub uname."""
import hashlib
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import io
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import threading
import unittest

INSTALLER = Path(__file__).resolve().parent.parent / 'site/install/install.sh'
TARGET = 'aarch64-apple-darwin'


def release_archive(version, corrupt_sums=False):
    """A tar.gz shaped like a Rava release: one folder with bin/ and SHA256SUMS."""
    name = f'rava-{version}-{TARGET}'
    files = {'bin/rava': f'#!/bin/sh\necho "rava {version}"\n', 'bin/rava-lsp': '#!/bin/sh\necho lsp\n'}
    sums = ''.join(f'{hashlib.sha256(text.encode()).hexdigest()}  {path}\n' for path, text in files.items())
    if corrupt_sums:
        sums = sums.replace(sums[:8], '00000000', 1)
    files['SHA256SUMS'] = sums
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode='w:gz') as archive:
        for path, text in files.items():
            data = text.encode()
            info = tarfile.TarInfo(f'{name}/{path}')
            info.size = len(data)
            info.mode = 0o755 if path.startswith('bin/') else 0o644
            archive.addfile(info, io.BytesIO(data))
    return buffer.getvalue()


class Quiet(SimpleHTTPRequestHandler):
    def log_message(self, *arguments):
        pass


class Installer(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        root = Path(self.scratch.name)
        self.site = root / 'site'
        self.home = root / 'home'
        self.home.mkdir()
        self.stubs = root / 'stubs'
        self.stubs.mkdir()
        self.uname('Darwin', 'arm64')
        handler = lambda *a, **k: Quiet(*a, directory=str(self.site), **k)  # noqa: E731
        self.server = ThreadingHTTPServer(('127.0.0.1', 0), handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.base = f'http://127.0.0.1:{self.server.server_address[1]}'

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.scratch.cleanup()

    def uname(self, system, machine):
        script = self.stubs / 'uname'
        script.write_text(f'#!/bin/sh\ncase "$1" in -s) echo {system};; -m) echo {machine};; esac\n')
        script.chmod(0o755)

    def publish(self, version, latest=True, tamper_archive=False, corrupt_sums=False):
        folder = self.site / 'releases' / version
        folder.mkdir(parents=True, exist_ok=True)
        data = release_archive(version, corrupt_sums)
        archive = f'rava-{version}-{TARGET}.tar.gz'
        (folder / archive).write_bytes(data + (b'x' if tamper_archive else b''))
        (folder / (archive + '.sha256')).write_text(f'{hashlib.sha256(data).hexdigest()}  {archive}\n')
        if latest:
            (self.site / 'versions.json').write_text(json.dumps({'latest': {'release': version, 'language': '0.0.2'}}))

    def run_installer(self, *arguments, path_has_bin=False):
        path = f'{self.stubs}:{os.environ["PATH"]}'
        if path_has_bin:
            path = f'{self.home}/.local/bin:{path}'
        environment = {**os.environ, 'PATH': path, 'HOME': str(self.home)}
        return subprocess.run(['sh', str(INSTALLER), '--base', self.base, *arguments], capture_output=True, text=True, env=environment)

    def test_it_installs_the_latest_release_and_links_the_programs(self):
        self.publish('1.2.3-rc-1')
        result = self.run_installer()
        self.assertEqual(result.returncode, 0, result.stderr)
        current = self.home / '.local/share/rava/current'
        self.assertEqual(current.resolve(), (self.home / f'.local/share/rava/versions/1.2.3-rc-1/rava-1.2.3-rc-1-{TARGET}').resolve())
        shown = subprocess.run([str(self.home / '.local/bin/rava')], capture_output=True, text=True)
        self.assertEqual(shown.stdout.strip(), 'rava 1.2.3-rc-1')
        self.assertTrue((self.home / '.local/bin/rava-lsp').is_symlink())
        self.assertIn('export PATH=', result.stdout)
        self.assertNotIn('export PATH=', self.run_installer(path_has_bin=True).stdout)

    def test_a_named_version_is_installed_instead_of_the_latest(self):
        self.publish('1.0.0')
        self.publish('2.0.0')
        self.assertEqual(self.run_installer('--version', '1.0.0').returncode, 0)
        self.assertIn('1.0.0', os.readlink(self.home / '.local/share/rava/current'))

    def test_running_it_again_is_safe_and_switches_to_the_newer_release(self):
        self.publish('1.0.0')
        self.assertEqual(self.run_installer().returncode, 0)
        self.assertEqual(self.run_installer().returncode, 0)
        self.publish('1.1.0')
        self.assertEqual(self.run_installer().returncode, 0)
        self.assertIn('1.1.0', os.readlink(self.home / '.local/share/rava/current'))
        self.assertTrue((self.home / '.local/share/rava/versions/1.0.0').is_dir())

    def test_a_download_that_does_not_match_its_checksum_installs_nothing(self):
        self.publish('1.0.0', tamper_archive=True)
        result = self.run_installer()
        self.assertEqual(result.returncode, 1)
        self.assertIn('does not match', result.stderr)
        self.assertFalse((self.home / '.local/share/rava').exists())
        self.assertFalse((self.home / '.local/bin').exists() and any((self.home / '.local/bin').iterdir()))

    def test_a_release_whose_files_differ_from_its_sums_is_not_activated(self):
        self.publish('1.0.0', corrupt_sums=True)
        result = self.run_installer()
        self.assertEqual(result.returncode, 1)
        self.assertIn('SHA256SUMS', result.stderr)
        self.assertFalse((self.home / '.local/share/rava/current').exists())

    def test_a_platform_without_a_qualified_release_is_refused_with_the_supported_list(self):
        self.publish('1.0.0')
        for system, machine in [('Linux', 'x86_64'), ('Linux', 'aarch64'), ('Darwin', 'x86_64')]:
            self.uname(system, machine)
            result = self.run_installer()
            self.assertEqual(result.returncode, 1, (system, machine))
            self.assertIn('no qualified release', result.stderr)
            self.assertIn('macOS on Apple silicon', result.stderr)
        self.assertFalse((self.home / '.local/share/rava').exists())

    def test_bad_versions_and_insecure_download_addresses_are_refused(self):
        self.publish('1.0.0')
        for bad in ['../x', 'a b', '1.0.0/../../x']:
            self.assertEqual(self.run_installer('--version', bad).returncode, 1, bad)
        environment = {**os.environ, 'PATH': f'{self.stubs}:{os.environ["PATH"]}', 'HOME': str(self.home)}
        result = subprocess.run(['sh', str(INSTALLER), '--base', 'http://example.org'], capture_output=True, text=True, env=environment)
        self.assertEqual(result.returncode, 1)
        self.assertIn('https://', result.stderr)
        unknown = subprocess.run(['sh', str(INSTALLER), '--bogus'], capture_output=True, text=True, env=environment)
        self.assertIn('unknown option', unknown.stderr)

    def test_an_unreachable_site_fails_without_installing(self):
        result = self.run_installer('--version', '9.9.9')
        self.assertEqual(result.returncode, 1)
        self.assertIn('cannot download', result.stderr)


if __name__ == '__main__':
    unittest.main()
